# Tasks

## 1. Delete

- [x] 1.1 `crates/ferret-research`, `crates/ferret-agent` removed, with their workspace entries
- [x] 1.2 `ferret-search/src/{dedup,evidence,highlights}.rs` removed — they were moved there for
      these two tools and nothing else calls them
- [x] 1.3 `parity/golden/{research,agent}/` and their fixtures removed

## 2. Unwire

- [x] 2.1 MCP: two tools, two parameter types, two handlers, `research_json`, `brief_json`
- [x] 2.2 CLI: `ferret research`, `ferret agent`
- [x] 2.3 `ferret-serve`: two routes, their OpenAPI paths, response-field lists, clamp rows, timeout rows
- [x] 2.4 `WebferretServer`'s `config` field, which only these two read
- [x] 2.5 `ferret-parity`'s two deserialisation arms
- [x] 2.6 Contract regenerated: 254 paths → 200, 17 enums → 12

## 3. Core

- [x] 3.1 `types/{research,agent}.rs` deleted; six enums (`ResearchDepth`, `ResearchQueryType`,
      `ResearchConfidence`, `SourceRejectReason`, `SourceRejectStage`, `AgentStepAction`) and their
      `as_str` impls; `ResearchGap` and `ComparisonTradeoff`
- [x] 3.2 `xtask`'s override tables lose every `("research", …)` and `("agent", …)` row
      (`TOOL_STRUCT_NAMES`, `FIELD_TYPES`, `EXACT_TYPES`, `COMMENT_OVERRIDES`,
      `DUPLICATE_STRUCT_PATHS`, `PRUNED_SUBTREES`)
- [x] 3.3 `tests/contract.rs` loses the enum round-trip mappings

## 4. Keep the record straight

- [x] 4.1 Serve parity compares against the capture **minus `REMOVED_TOOLS`**, so the suite still
      checks the reference rather than a hand-edited expectation
- [x] 4.2 `SearchService::raw_pool` stays, with its doc comment rewritten: it was added for research,
      `bing_probe` still uses it, and it is the obvious shape for the next merge-on-URL reader
- [x] 4.3 `verify`'s `synthesis` reason no longer points at tools that do not exist
- [x] 4.4 The archived `m7-research` and `m8-agent` records stay untouched

## 5. Close-out

- [x] 5.1 `cargo test --workspace` — 622 → 527 tests
- [x] 5.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets` — 0
- [x] 5.3 `cargo run -q -p ferret-parity -- check` — 133 → **119 files**
- [x] 5.4 `node parity/derive-contract.mjs --check`
- [x] 5.5 `ferret serve` still answers `/v1/tools` with eight rows, and `/v1/research` is a 404

## Outcome

Eight tools. Two crates, three shared modules, six enums, two generated type modules and fourteen
captures gone.

The removal is the first change in this project that shrinks the surface, and the shape of it is
worth recording: nothing was replaced, nothing was renamed, and the archived records of having built
the two tools were left in place. A project that can only grow is a project that cannot correct a
decision.

The code count is worth noting too: the two deleted crates were 3,845 + 1,907 source lines, and both
were among the most explicitly transcribed parts of the tree. Removing them lowers the derived
count — it does not make the remainder original. That is the next problem, and it is why `spec/`
exists.
