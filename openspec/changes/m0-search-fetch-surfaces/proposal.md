## Why

`establish-contracts` proved the types can read the reference's output. It proved
nothing about whether a running binary can *produce* it. Until one can, the
contract is an assertion with no subject: every later change would be built on
types that have never carried a live request.

This change builds the thinnest vertical slice that makes the contract real —
two engines, one HTTP tier, and both surfaces — so that "parity" can be measured
on a moving process instead of a golden file.

## What Changes

- Add `ferret-config`, `ferret-http`, `ferret-search`, `ferret-fetch`,
  `ferret-mcp`, `ferret-cli` as workspace crates.
- Implement **fast-tier search**: intent classification → two engine adapters →
  parallel dispatch with per-engine deadlines → reciprocal-rank fusion →
  `SearchOutput`, including `status` / `reason` / `engine_telemetry` /
  `engine_warnings` / `engine_pool`.
- Implement **HTTP-tier fetch**: one GET, capped body read, HTML → markdown,
  metadata, links, and an honest `browser_unavailable` failure when the page would
  need rendering. No browser tier in this change.
- Both surfaces over one payload: `ferret mcp` (stdio) and `ferret search|fetch`
  with `--json`, including the three documented projections and the CLI-vs-MCP
  failure shape split.
- Add **degradation parity** to `ferret-parity`: run the reference and the port
  at the same moment over the fast-tier fixture subset and compare `status`,
  `reason`, engine sets and warning codes. URL overlap is reported, not asserted.

## Capabilities

### New Capabilities

- `core/surfaces` — the CLI and MCP projections of a single payload: subcommand
  set, `--json` contract, exit codes, tool registration, schema derivation, and
  the failure-shape split.
- `search/orchestration` — engine dispatch, per-engine budgets, rank fusion,
  score components, and the honest degradation vocabulary (`status`, `reason`,
  `engine_warnings`, `engine_pool`).
- `fetch/tiers` — the tier ladder and its escalation rules. This change lands the
  HTTP rung only; the ladder's shape and its failure vocabulary land with it so
  later rungs slot in without redefining the contract.

### Modified Capabilities

None. No existing requirement changes.

## Impact

- **New crates**: six, with `ferret-cli` as the only binary producer.
- **Parity layer owned**: degradation parity, defined here and exercised by this
  change. Shape parity continues to gate every build. Ranking parity remains
  deferred, and no threshold is introduced.
- **Consumes**: `ferret-core` types, `enums`, `ErrorCode`, `StageEnvelope`.
- **Mirrors**: `src/search/core/{orchestrator,engine-base,intent-router}.ts`,
  `src/search/engines/{duckduckgo,bing}.ts`, `src/fetch/{router,http-client}.ts`,
  `src/server.ts`, `src/cli/index.ts`.
- **Not covered**: verticals beyond `general`, content enrichment (`read: N`),
  rerank, the TLS and browser tiers, caching, all other tools.
