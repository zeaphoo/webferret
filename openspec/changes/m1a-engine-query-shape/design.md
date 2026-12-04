# Design

## Where the investigation went, including the wrong turns

The value of this record is mostly in what was disproved. Six hypotheses were tested
and rejected before the real causes surfaced, and each rejection cost an hour that a
correct metric would have saved.

| # | hypothesis | how it was tested | result |
|---|---|---|---|
| H1 | the pinned platform is wrong | 2 profiles × 3 platforms, counting on-topic results | **rejected** — all six combinations identical once the query string was right |
| H2 | `Accept-Language` on the warm-up sets the market | warm-up with and without the header, 6 queries each | **rejected** — 60/60 either way |
| H3 | the warm-up body must be drained for connection reuse | drained it, re-measured | **rejected as the cause**, kept as correct practice |
| H4 | one warm-up visit is not enough, two are | measured 1, 2, 3 visits | **partly true, not the cause** — an extra request changed 10/60 to 60/60 in one window and did nothing in another |
| H5 | the request must not override the profile's `Accept` | removed the override, re-measured | **rejected** |
| H6 | a real browser would pass where impersonation does not | rendered the same SERP in Chrome for Testing | **rejected** — the browser got the same decoy |

The measurement that finally worked was a control: run the port's probe and the port's
CLI on the same query, interleaved, same minute. Probe 3/3 clean, CLI 0/3. Two code
paths, one difference — the probe built the URL from the reference's source and the
CLI built its own.

Before that, every measurement was confounded. The single worst mistake, recorded so
it is not repeated: the first profile sweep counted occurrences of the string
`b_algo` in the HTML and concluded a profile was "working" from CSS class definitions
in the page head. Parsing the page properly showed ten unrelated results in the same
body.

## D1 — the query string is part of the contract, not a detail

`?q=…&setlang=en&form=QBRE`, copied parameter for parameter from the reference's
`bing.ts` and from its comment ("the measured on-topic shape: English UI, form=QBRE,
and no market or result-count parameter"). `cc` is added only for a non-US country,
because the reference treats US as identical to the default and sending `cc=us` would
itself be a difference.

This is treated as a testable property (`the_query_carries_the_measured_on_topic_shape`)
rather than a comment, because the failure mode is silent: the response is a 200 with
ten parseable results.

## D2 — preparation runs before the query clock

`Engine::prepare()` is a new trait method, defaulted to a no-op, called concurrently
for every selected engine at the start of `SearchService::search`, before `started` is
captured. The adapter delegates to `EngineClient::prepare`, which warms the session if
it has one.

The alternative considered: raise `FERRET_POOL_SOFT_DEADLINE_MS`. Rejected — the
deadline is a real product decision (a fast tier that answers in 3.5 s), and letting a
one-time cost eat it would make the first query of every process slower and less
reliable than the rest, which is exactly the bug.

Idempotent by construction: `ferret_tls::Session::warm_up` memoises in a `OnceCell`, so
the second and later searches pay nothing.

## D3 — a decoy gets one retry, and only the engine can spot it

`is_decoy(query, results)` lives in `engines/mod.rs`: true when the set is non-empty and
**no** result survives the off-query test. The adapter retries at most twice in total.

Bounded at two rather than a loop because a decoy is a first-answer behaviour: an
unbounded retry would turn a persistently blocked engine into a self-inflicted rate
limit against an origin that is already unhappy.

Placed in the adapter, not the pool, because the pool does not parse. A pool-level
retry would re-request an engine whose parse is fine.

## D4 — the profile default stays `chrome149`/`macos`, and now on evidence

The reference pins `chrome_142` on `windows` for its engine session. Measured with the
query string fixed, one query per fresh session, 6 queries per run:

| profile / platform | parsed | on-topic |
|---|---|---|
| chrome142 / windows (**the reference's**) | 60, 57, 60 | **10, 10, 10** |
| chrome142 / macos | 60 | 60 |
| chrome149 / windows | 60, 60 | 60, 60 |
| chrome149 / macos (**the default**) | 60, 60, 60, 60 | 60, 60, 60, 60 |
| chrome143 / windows | 60 | 60 |
| chrome143 / macos | 60 | 60 |

So the single blocked combination is the one the reference uses. This is the honest
explanation of the parity number below, and it is also a caution: a pinned browser
identity goes stale, and the failure is a page of plausible unrelated results rather
than an error.

`macos` as the default platform stays. It was chosen in the previous change on the
strength of a measurement that turned out to be counting CSS, so it was luck rather
than judgement — but it is now re-measured on a metric that means something and it
holds. `chrome149` replaces `chrome149` nowhere: it was already the default.

## D5 — 7/19 is where this change stops, and why that is the right number

Full run, `--repeat 3`, 19 general fixtures:

| | count |
|---|---|
| agree | 7 |
| disagree, reference `failed/off_query` while the port returns results | 10 |
| disagree, structural (engine-count and array-query fan-out) | 2 |

The port is **3/3 stable on 17 of 19** fixtures, so it is not flapping. On the 10
disagreements the reference's own telemetry shows it received 7 or 10 raw results and
its guard dropped the set as off-query, while the port received on-topic results for
the same query in the same minute:

```
zig comptime            ref: bing 7 results → all dropped as off_query → failed
                        port: 10 results, "Comptime | zig.guide" first → partial
Phoenix framework …     ref: bing 10 results → all dropped as off_query → failed
                        port: 10 results, "Phoenix Framework Deployment Guide" → partial
```

Reaching 15/19 from here would mean making the port fail the same way. The parity
harness reports these correctly as disagreements; it is the *target* that was wrong,
not the instrument. A parity number measured against a reference that is being served
decoys measures the reference's luck.

The two structural disagreements are real and belong to the next change: `t01` and
`m01` are array queries, where the reference fans out to 4 and 5 engine dispatches and
the port sends 3.

## D6 — one thing from the previous change is now known to be necessary

Draining the warm-up response body stays. It was not the cause of the decoys (H3), but
an unread response cannot be returned to the connection pool, so the query after it
would open a fresh TLS connection and the warm-up would have bought a cookie jar with
no warm connection. That reasoning is unchanged and the code comment now says it is
correctness rather than a fix.

## Risks

| risk | mitigation |
|---|---|
| the decoy retry doubles the request count when an engine is blocked | bounded at two attempts; the engine also lands in the ledger and rests, so a blocked origin is not hammered |
| `setlang=en` freezes the answer language | `EngineQuery::language` still overrides it per query; a multilingual vertical is `m3` work and can set it |
| a pinned profile going stale is silent | `bing_probe` is a kept tool, not scratch: it reports on-topic counts per profile so the next staleness is one command away |
| the reference improving its profile would flip the parity number back | that is a good outcome and the harness would show it; nothing here depends on the reference staying broken |
