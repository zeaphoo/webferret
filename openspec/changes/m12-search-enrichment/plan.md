# Implementation plan — search enrichment

Four reviewable slices, each ending in a green test command. The dependency direction is fixed at
the start and does not change: `search` finds, `fetch` reads, the surfaces wire them in that order.

## Slice 1 — the contract grows without breaking

- Two request-side enums and one optional response field per affected payload.
- No captured payload changes: every addition is `Option<T>` with `skip_serializing_if`.
- Gate: `cargo test -p ferret-core`.

## Slice 2 — the search side

- Filters and the four tiers in `ferret-search`.
- The only behavioural risk is the status of a filtered-out set; the test that covers it also
  covers the telemetry counts, so a regression in either shows up.
- Gate: `cargo test -p ferret-search`.

## Slice 3 — the reading side

- A new module in `ferret-fetch`; it mutates `SearchOutput` and never touches `ferret-search`.
- Passage offsets are the part most likely to be subtly wrong; the test slices the source by the
  reported span and compares it to the excerpt, so an off-by-one is a failure rather than a
  plausible-looking citation.
- Gate: `cargo test -p ferret-fetch --lib`.

## Slice 4 — surfaces, budgets, docs

- MCP and CLI wire the same plan; the CLI duplicates the validation sentences on purpose because
  its exit code is the contract there.
- `fetch`/`crawl`/`extract` budgets reuse `ferret-core::tokens`; `extract` gets the only new wire
  fields.
- Gate: `cargo test --workspace`, `cargo clippy --workspace --all-targets`.

## Estimated size

| slice | source | tests |
|---|---:|---:|
| contract | ~120 | ~40 |
| search | ~420 | ~180 |
| reading | ~500 | ~220 |
| surfaces + budgets | ~260 | ~120 |
| docs + spec deltas | ~450 | — |

## Risks

- **Status semantics.** A narrow that removes everything must be `empty`, not `failed`. Pinned.
- **Cache contamination.** A narrowed answer must never be stored under the bare query. Pinned by
  the "narrowed search does not store" test.
- **Fast-tier drift.** Reading in `ferret-search` is forbidden by a dependency test; the
  `fetch_time_ms: 0` assertion remains.
- **Offsets.** Character offsets, not bytes; the slicing test uses the reported span.
