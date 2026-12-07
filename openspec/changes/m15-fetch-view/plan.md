# Implementation plan — fetch view

Two pure operations, one view function, two modes, one document format.

1. **`ferret-core::text`** — no I/O, exhaustively tested: headings, sections, truncation.
2. **`fetch_view`** — three fields applied in order; one test per rule.
3. **`FetchMode` + `cache_only`** — a second entry point rather than a wider `FetchRequest`, so the
   crawler, watch and clone keep their existing calls.
4. **PDF** — one branch in `http_attempt`, one dependency, two integration cases.
5. **Surfaces/docs** — the same options everywhere, and a spec that states the miss rule.

## Risks

- **Silent full-page fallback.** Removed by emptying the body.
- **Truncation mid-sentence.** The 70% boundary rule is shared with the token cutter.
- **PDF branch breaking non-PDF reads.** Detection is narrow (declared type or `%PDF`) and the
  fallback is the previous behaviour.
