## Context

See `proposal.md` — Why, and `..//m0-search-fetch-surfaces/live-parity-analysis.md`
for the measurement that motivated this change.

The constraint that shapes the design: **the acceptance criterion is a number from a
live comparison**, not a unit test. Everything here has to be observable through
`parity live`, and everything that cannot be measured there is out of scope.

## Goals / Non-Goals

**Goals**

- Make the engine lane look like one consistent browser to an origin.
- Keep the failure vocabulary unchanged, so nothing a caller handles moves.
- Reach at least 15/19 agreement on the parity fixtures.

**Non-Goals**

- The fetch ladder's TLS rung. `fetch` is unstuck by a browser, measured; adding a
  TLS rung there would be a third mechanism nobody asked for.
- Proxies, residential egress, or anything that changes the IP. The measured
  failures are not IP-shaped: the same IP gets results through a sessioned client.
- Retries beyond what the existing breaker already does.

## Decisions

### D1. `wreq` + `wreq-util`, pinned to one profile

`wreq` is the Rust client the reference's `wreq-js` binding wraps, so this is the
same transport the reference uses rather than an approximation of it. `wreq-util`
supplies the named profiles (`Chrome149`, `Chrome148`, …, `Firefox*`, `Safari*`) and
the `Platform` pairing.

Pinned, not random: `Emulation::random()` exists and would be wrong here. A single
host presenting a different browser on every run is a stronger signal than a slightly
uncommon one, and parity needs a repeatable baseline.

Profile is `Chrome` on the host's own platform. Claiming macOS from a Linux box
would make the header set disagree with the transport, which is the exact
incoherence this change exists to remove.

*Alternative rejected:* `curl-impersonate` as a subprocess. It works, but it moves
every engine request through a process spawn and adds a C dependency for something
a Rust crate already does.

*Alternative rejected:* waiting for `wreq`'s own preset API. The published
`6.0.0-rc.31` exposes only a builder; `wreq-util` is the crate that owns the
profiles.

### D2. A new `ferret-tls` crate rather than growing `ferret-http`

`ferret-http` is the plain rung and stays that way. Two clients in one crate would
make it ambiguous which one a new call site gets, and the whole point of the ladder
is that each rung is identifiable.

`ferret-tls` exposes one type with the same shape as the plain client, so an adapter
does not branch on which it holds.

### D3. Per-engine jars, one warm-up each, memoised per process

A `Session` owns a client and a jar; `Session` instances are keyed by engine name in
the orchestrator's roster. The warm-up is an `OnceCell`-style flag per session, not
per request.

The warm-up target is the origin the engine will be queried at, chosen per adapter
(the reference visits `lite.duckduckgo.com/lite/` and `bing.com`). A warm-up failure
is logged and ignored: it is an optimisation, and failing a query because a
courtesy visit failed would be worse than the block it tries to avoid.

### D4. Degraded transport is a telemetry field, not a new failure

`EngineTelemetry` already carries `outcome` and `error`. The reference has a
`transport: 'degraded'` marker for exactly this. This port adds the same idea to the
adapter's outcome rather than inventing a failure class.

Rationale: a caller branches on `challenge`/`rate-limit`/`timeout`/`error`. Adding
`degraded` there would force every caller to learn a fifth case for something that
changes how much to trust a result, not what happened to it.

### D5. Acceptance is the parity number, and it is allowed to be partial

15/19 is the target. The four that may remain are structural, not transport-shaped:
`t01` and `m01` differ because of verticals and array dispatch this change does not
implement, and `u01` differs because Wikipedia is too willing on a nonsense query.

Recording the expected residual matters as much as the target: a change that says
"reach 19/19" would be asking the transport to fix scope it does not own.

## Risks / Trade-offs

**The pinned profile could itself become the block.** If Bing decides Chrome 149 on
Linux is suspicious, this change makes things worse rather than better.
→ Mitigation: the profile is one config value (`FERRET_ENGINE_PROFILE`), and the
parity run is the check. A regression shows up as fewer than 7 agreements, which is
worse than the status quo and therefore visible.

**`wreq` is a release candidate.** `6.0.0-rc.31` can change under us.
→ Mitigation: pinned to an exact version, exercised by unit tests that do not need
the network, and confined to one crate so replacing it is contained.

**Warm-up adds latency to the first query per engine.**
→ Mitigation: it happens once per process, concurrently with the pool's dispatch
setup rather than before it, and its budget is capped.

**Two HTTP stacks in the binary.**
→ Mitigation: accepted deliberately. `ferret-http` serves page bodies where identity
does not matter; `ferret-tls` serves engines where it does. Merging them would make
the difference invisible.

## Migration Plan

Greenfield within the workspace. Rollback is `git revert`; `FERRET_ENGINE_TRANSPORT=http`
disables the new lane at runtime, which is also how to confirm a regression is
transport-shaped.

## Open Questions

- Which exact profile version maximises agreement on this host. Answerable by running
  `parity live` with two or three profiles; it changes a constant, not the approach.

---

## Outcome: a negative result, and a fix to the instrument

**Acceptance was 15/19. It is not met.** With `--repeat 3` the picture is stable and
worse than the single-sample run suggested: 1 of 6 fixtures agrees, 5 disagree, and
both sides hit their modal verdict in 3 of 3 runs. The difference is systematic, not
noise.

### What was built

The planned mechanism exists and works: `ferret-tls` presents a pinned TLS/HTTP2/
header profile through `wreq` + `wreq-util`, keeps a per-engine cookie jar, visits
the origin once before the first query, and reports a degraded transport through
`engine_telemetry` when it falls back to the plain client. Engine adapters take one
`EngineClient` and do not branch on which transport they hold.

### What it did not do

It did not change what Bing returns to this port. Five profiles were tried against
the same query, each with a warm-up:

| profile / platform | on-topic results |
|---|---|
| Chrome149 / Linux (the host) | no |
| Chrome149 / macOS | no |
| Chrome143 / macOS | no |
| Chrome148 / Windows | no |
| Firefox144 / macOS | no |
| Safari26 / macOS | no |

Matching the reference's query shape (`setlang=en`, `form=QBRE`, no market
parameter — read from `src/search/engines/bing.ts`) did not change it either, on
either transport.

### One design decision this run corrected

D1 said the claimed platform should be the host's own, reasoning that a coherent
identity beats a rare one. The first profile sweep showed Chrome on Linux returning
an empty result list while every other combination returned something. The default
is now macOS, not the host — overridable through `FERRET_ENGINE_PLATFORM`.

An earlier reading of that same sweep concluded the fix was found, because it counted
substring matches of `b_algo` in the raw HTML. Counting selectors is not counting
results; the parsed page was Chinese pages about natto. The check that would have
caught it — "does the HTML contain a domain that belongs in the answer" — is now the
one used in the table above.

### The instrument was wrong, and that mattered more

The first `parity live` run took one sample per fixture. The reference was then
observed returning results on two of three identical runs of one query and failing
on the third. A single sample cannot separate a systematic difference from a flaky
origin, and the 7/19 it produced was reported as if it could.

`--repeat N` now takes the modal `(status, reason)` per side and records how many
runs agreed with it. A comparison where either side scores below `N` is visibly
weaker rather than silently averaged.

### What is left, and what is not worth doing

The remaining difference is not the profile, the headers, or the query shape. The
one structural difference not yet replicated is the reference's `EngineSession`
lifetime: it is created once and reused, and its connection is warm for every
subsequent query, whereas this port builds a session per process and per engine but
has not verified connection reuse across the warm-up and the query.

That is the next thing to measure, and it is a measurement — not more profile
tuning. If it also fails, the conclusion to record is that Bing decides on something
neither implementation controls, and that the honest comparison is degradation
behaviour rather than result parity.

### Why the code stays

The transport is strictly closer to a browser than a bare client, it is what
`search/engine-sessions` requires regardless of whether it moves this particular
number, and it carries the degraded-transport reporting that makes a soft block
traceable. Removing it because it did not fix one origin would be discarding the
diagnostic with the symptom.
