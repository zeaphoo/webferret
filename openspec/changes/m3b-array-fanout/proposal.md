# A query can be a list, and one query can be asked more than once

## Why

The reference's `search` tool takes `query: string | string[]` (`types.ts:427`). An array
means "hedge these phrasings at once": every engine is asked every query, and the ranked
lists are fused, so a caller who is unsure what an engine will match can supply three
spellings and pay for one call.

This port takes one string. That is a missing capability on the tool surface, not a
ranking nicety: an MCP client sending an array gets a schema error today.

The same code path is what the reference uses to ask **one** query more than once. Three
documented variants fire concurrently for a single-query call:

| variant | fires when | why |
|---|---|---|
| error-token | the query carries an atomic code token (`ERR_MODULE_NOT_FOUND`, `error[E0499]`) | engines return on-target fix pages for the bare token and nothing for the natural-language form |
| rare-term quoted | the query carries a compound token (`sqlite-vec`, `rrf_k`, `fts5`) | quoting it coaxes exact-match pages out of engines that would otherwise drop the hyphen and search the dominant word |
| entity / collision | the query looks like a brand collision | needs the brand-collision detector, which this port does not have |

The first two are structural and testable; the third depends on machinery that arrives with
`find-similar`/`research`. This change does the first two and says so.

## What changes

- **`query` accepts a list.** Normalised the reference's way — trimmed, empty dropped, and
  de-duplicated by a case-and-whitespace-insensitive key while keeping the first spelling.
- **Fan-out with per-query dispatches, fused.** Every selected engine is asked every query,
  and the per-query ranked lists are fused by reciprocal rank. Telemetry is aggregated per
  engine the reference's way: latencies and counts summed, an error status winning over
  `ok`, `dedup_kept` counted against the final fused set.
- **`queries_executed` reports what was actually dispatched**, including any variant, and
  excluding a variant that no engine was reached for.
- **`query` in the response is the display form**: the inputs joined with ` | `, which is
  what the reference echoes.
- **Two variants fire concurrently for a single query**: the bare error token and the
  quoted compound term. Both are reported in `query_understanding.rewrites` so an
  auto-fired variant cannot be mistaken for caller input.

## What is explicitly NOT covered

- **Entity-collision, brand-collision and lexical-collision variants.** Each needs the
  detector that decides when to fire, and firing wrongly costs an engine sweep on every
  query. Deferred with `find-similar`.
- **Low-recall expansion** (a static synonym map that fires once when the first pass
  finds three results or fewer). It needs a curated lexicon; the reference's is a specific
  map this change would have to copy wholesale to be comparable.
- **Domain filters and date filters as fan-out inputs.** Neither exists on the port's tool
  surface yet; the reference's fan-out passes them per dispatch.
- **The 40% recall buffer** (`bufferedMaxResults`), which over-fetches before the score
  floor trims. The floor is `m5`'s.

## Parity layer this change is accountable for

**Shape parity**, because this is a tool-surface change: `queries_executed` is an array in
the contract, `query` is a string, and both are already modelled. The fan-out must not
change the fields of a result.

Degradation parity is not claimed. The parity harness sends one query per fixture, so an
array path cannot move that number; what it can do is change the *single*-query path,
because the variants fire there. That is measurable and the change re-runs the harness to
confirm it does not regress.
