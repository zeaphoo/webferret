# Implementation plan — opt-in reranking

1. **Client** (`rerank.rs`): a small, strict adapter. Tests use a loopback server to pin the
   request shape, ordering, malformed answers and key handling.
2. **Service wiring**: build the client in `SearchService::build`, make `assemble` async, insert the
   rerank step before filters.
3. **Config**: four fields, validated at load.
4. **Docs/spec**: the contract, the order of operations and the divergence.

## Risks

- **Trusting a half-broken ranking.** Every malformed answer is an error.
- **Counts drifting from the answer.** Threshold runs before telemetry.
- **Key leakage.** Only a header; `Debug` redacts; no error string carries it.
- **Changing the default.** No base means no client; the keyless path is untouched, and the existing
  fusion tests still assert it.
