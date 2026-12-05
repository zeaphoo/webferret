# Design

## D1 — the aggregation is the interesting part, not the fan-out

Dispatching N engines × M queries is a loop. What decides whether the result looks like
the reference's is how the *per-dispatch* outcomes collapse into one payload, and the
reference does it in a specific way that this port must copy:

| field | rule |
|---|---|
| `engine_telemetry[].latency_ms` | **summed** across dispatches |
| `engine_telemetry[].result_count` | **summed** |
| `engine_telemetry[].dedup_kept` | counted against the **final fused** set, summed |
| `engine_telemetry[].outcome` | `error` if any dispatch errored, else `ok`; `skipped` only when never dispatched |
| `engine_telemetry[].error` | the first non-empty message |
| `engines_used` | engines with `dedup_kept > 0` — "who ended up in the answer", not "who fired" |
| status/reason | computed from the **fused** results and the aggregated telemetry, not per dispatch |

The one that matters most is `engines_used`: the reference changed it to be derived from
`dedup_kept` precisely so an engine that fired and contributed nothing does not appear.
Deriving it from "this engine was dispatched" would list an engine that answered with
results the fusion deduplicated away, and a caller counting sources would be misled.

Two dispatches of the same query count the same engine twice in the sums. That is
deliberate: the telemetry is describing how much work the engine did for this call.

## D2 — variants are bounded, named, and reported

A variant is a *second dispatch of the same call*, so the budget is the design: at most two
extra dispatches for a single-query call, never for an array call (the caller already
supplied their variants), and never for `images`.

Each is suppressed when it would be a no-op — equal to the original after trimming and case
folding — and each is listed in `query_understanding.rewrites` when it fires. That last
part is not cosmetic: without it a caller reading `queries_executed` sees a query they did
not write and cannot tell whether their input was mangled.

## D3 — the two variants that ship, and why not the third

`extract_error_tokens` already exists: the broad token family from the intent router, i.e.
any ALL-CAPS run of five or more or a PascalCase `*Error`. The bare-token variant is
`tokens.join(' ')`, which is what the reference sends.

`build_rare_term_variant` quotes compound tokens. A compound token is recognised by shape
alone — hyphenated, `snake_case`, or a two-or-more-letter word with a digit suffix
(`vec0`, `fts5`) — with no lexicon, which is what makes it portable:

- `[a-z0-9]+(-[a-z0-9]+)+`
- `[a-z0-9]+(_[a-z0-9]+)+`
- `[a-z]{2,}\d+` — and not `v18`, because the letter prefix must be at least two

The entity/collision variant is **not** ported. It fires on `detectEntityCollision`, a
brand-collision detector with its own heuristics and its own warning type; firing it
without that detector would mean firing on every capitalised head ("React hooks useEffect
cleanup") and paying an engine sweep for nothing. Its absence is recorded in the tool's
documentation rather than left for someone to discover.

## D4 — one RRF stage or two

The reference fuses twice: once per dispatch (engine lists → ranked list) and once across
dispatches (ranked lists → final). This port has the first stage already
(`fusion::fuse`), and the second is a short pass over URL-keyed lists with the same
`k = 60`, renormalising `relevance_score` by the maximum observed score.

Two stages rather than one flat pass over every (engine, query) list, because that is what
the reference does and the two are not equivalent: a flat pass lets an engine that answered
three queries accumulate three contributions and outrank an engine that answered one
correctly. The per-dispatch stage is what keeps each query's opinion at equal weight.

## D5 — the single-query path changes too, and must not regress

Because the variants fire for a single query, this change touches the path the parity
harness measures. `error[E0499] cannot borrow as mutable` gains a second dispatch for
`E0499`, and `sqlite-vec` style queries gain a quoted variant.

The harness comparison is on `status`, `reason` and the engine-name *set*, so an extra
dispatch does not change the set — but the extra results can change the fused ordering and
therefore the count. The change re-runs the harness and reports the number either way; a
regression there would be reported, not hidden.

## Risks

| risk | mitigation |
|---|---|
| an array of 10 queries multiplies engine load 10× | the max is the caller's input; the reference caps nothing either, and the per-dispatch budgets still apply |
| a variant fires on a query that did not need it | bounded to two, suppressed when identical, reported in `rewrites`, and only for compound/error shapes — not for ordinary words |
| telemetry sums double-count an engine | that is the reference's rule; the fields are "work done", and `engines_used` is the field that answers "who contributed" |
| the extra dispatch slows the fast tier | dispatches run concurrently, so the wall time is the slower of the two, not the sum |
