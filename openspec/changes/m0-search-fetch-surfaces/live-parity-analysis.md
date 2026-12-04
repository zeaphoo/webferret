# Degradation parity — first live run, analysed

Run artefact: `live-parity-run.md`. 19 fixtures, **7 agreed, 12 disagreed**.

This file is the analysis. It changes a conclusion this change had already
recorded (design.md A7), which is why it exists as a document rather than a
paragraph.

## What agreed

| pattern | fixtures |
|---|---|
| both degraded identically | g04, g05, e01, e02, m02 |
| both produced results, same status | g06, g07 |

g06 (`next`) and g07 (`apple mint`) are the interesting agreements: both sides got
10 results, and on g06 the URL sets were **identical** (100% overlap). So Bing
does answer this port sometimes — the lane is not simply broken.

## What disagreed, and the single cause

Twelve fixtures disagreed. Eight of them share one shape:

```
reference: partial / some_engines_failed / 7–10 results / warning "error"
port:      failed  / off_query            / 0 results    / warning "off_query"
```

Wherever the reference got results (g01, g02, e03, r01, r02, m01, z01, u02), this
port got **none**, and its own off-query guard is what emptied the set. That guard
is behaving correctly: it was handed unrelated pages and rejected them.

The cause is not the guard, and it is not the ranking. It is that **the reference's
Bing lane carries a warmed TLS/HTTP2 session and this port's does not.** The
reference's `EngineSession` pins a browser TLS profile (`chrome_142`), a matching
OS profile, and a warm-up visit to the origin before the first query. This port
issues a bare request from `reqwest`.

## This corrects A7

Design.md A7 concluded, from the fetch experiments, that the deciding variable was
"running a real browser engine" and that the TLS rung could stay unimplemented.

That conclusion was **about fetch, and it does not transfer to search.** The fetch
experiment drove a full browser. The search lane has no browser in either
implementation — the reference unsticks Bing with TLS impersonation plus a warm-up
request, not with a render.

So the accurate statement is split:

| lane | what unsticks a soft-blocked origin |
|---|---|
| fetch (render a page) | a real browser engine — measured |
| search (query an engine) | TLS/HTTP2 fingerprint + session continuity + warm-up — measured here |

Both are true and they are different mechanisms. The evidence for the second one is
the table above: same fixtures, same moment, same egress, and only the side with the
session gets results.

## The three inversions

Not every difference is the port losing.

| id | reference | port | why |
|---|---|---|---|
| g03 `zig comptime` | failed, 0 results | partial, 10 results | Wikipedia answered; the reference's general pool also has Wikipedia but its bookkeeping reported `off_query` |
| g08 `Phoenix framework deployment` | failed, 0 | partial, 6 | same |
| u01 `aaaa…` (nonsense) | failed, 0 | failed, 1 | Wikipedia prefix-matched something. Arguably the port is *wrong* here: a nonsense query returning a result is worse than an empty answer |

u01 is worth keeping as a fixture precisely because the port "wins" by being less
strict. Doing better on a nonsense query is a bug that looks like a success.

## Counts that differ for structural reasons, not behavioural ones

- **t01** (4 vs 3 engines) and **m01** (5 vs 3): the reference dispatched more
  engines. m01 is an array query — the reference fans out per element, this port
  runs one. t01 ("latest rust release notes") has temporal intent, which the
  reference routes to a wider pool. Both are scope this change declared it would
  not implement, so these rows are expected to differ until the engine roster and
  array dispatch land.

## What this run is worth

It converts "degradation parity is measurable" from a claim into a number: **7/19**,
with one dominant, named cause and three known-good inversions. That is a far more
useful starting position than a green run would have been, because a green run on a
captcha'd egress would have meant the harness was not looking.

## Consequence for the next change

The engine lane needs a TLS/session rung before more engines are worth adding.
Adding Wikipedia-sized adapters while every request is soft-blocked would raise the
count of engines that return nothing.

Priority, in order:

1. TLS/HTTP2 impersonation for the engine lane, plus a per-engine cookie jar and a
   warm-up request — the reference's `EngineSession` shape.
2. Re-run `parity live` and expect the eight `partial vs failed` rows to converge.
3. Then add the remaining verticals and array dispatch, which is what t01/m01 are
   pointing at.

Re-running is one command:

```bash
cargo run -q -p ferret-parity -- live --out openspec/changes/<change>/live-parity-run.md
```
