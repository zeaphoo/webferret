## Why

Feature parity with webferret is only meaningful if it is measurable, and the only
thing a caller can actually depend on is the wire format. That format is now
captured (`contracts/`, derived from 71 real calls), but it exists as generated
markdown with no owner, no acceptance criteria and no test that fails when the
Rust port drifts. Every later change — the seven that follow — will encode this
format into types, so pinning it now is cheap and pinning it later is a rewrite.

## What Changes

- Turn the generated contract into three owned capability specs:
  the response envelope, the parity definition, and the cache semantics that the
  envelope's failure modes depend on.
- Add a `ferret-core` crate whose types are derived from
  `contracts/fields.json`, with conditional fields as `Option<T>` carrying the
  same triggering condition the capture observed.
- Add an offline **shape-parity test** that walks every golden file and asserts
  the Rust types round-trip it. This is the gate that makes "parity" a build
  failure rather than a claim.
- Record three deliberate divergences from the reference, with reasons: the
  uncached page bodies on `search`, the fail-fast browser tier, and the fixed
  triple projection of the payload.
- Declare the ranking-parity threshold **unset** rather than guessed, because
  this environment cannot produce a healthy SERP.

## Capabilities

### New Capabilities

- `core/response-contract` — the error envelope, the conditional-field rule, the
  three surface projections (CLI / MCP / stream), and the closed value sets.
- `core/parity` — what "parity" means at each layer, which layer each test
  covers, and what is explicitly deferred.
- `core/cache-semantics` — what may be cached, under what key, for how long, and
  the machine-failure vs page-failure distinction that decides whether a result
  is a settled read.

### Modified Capabilities

None. This is the first change; the capability inventory is empty.

## Impact

- **New code**: `crates/ferret-core` (types, error envelope, serde conventions),
  `xtask/parity` (the offline shape check).
- **Inputs consumed**: `contracts/fields.json`, `contracts/enums.md`,
  `contracts/report.md`, `parity/golden/**`.
- **Mirrors**: `src/types.ts` (1458 lines), `src/server/tool-schemas.ts`,
  `src/search/status.ts`, `src/cache/db.ts` and `src/cache/migrations/`.
- **Parity layer owned**: shape parity (blocking, offline). Degradation parity is
  defined here but exercised from `m1` onward. Ranking parity is declared
  deferred.
- **Not covered**: any tool implementation, the engine layer, extraction quality,
  the MCP transport, and the seven milestone changes that follow.
