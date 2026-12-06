# m10-drop-research-agent

## Why

`research` and `agent` are removed from this build. Both were ports of the reference's tool
directories (`src/research/`, `src/agent/`), and both are the two most explicitly derived parts of the
codebase — `research/brief.ts`, `decompose.ts`, `pipeline.ts`, `render-brief.ts` and
`agent/planner.ts`, `executor.ts`, `pipeline.ts`, `relevance.ts` are named in the module headers, and
`brief.rs` reproduces an upstream off-by-one **deliberately**, with a test holding it in place.

Removing them is a decision about provenance and about product, and the two agree: a tool that sells
itself as "the answer without a model" is a hard thing to maintain honestly, and every one of its
captures came back as decoy pages anyway.

## What changes

- **Two crates deleted**: `crates/ferret-research`, `crates/ferret-agent`.
- **Three `ferret-search` modules deleted**: `dedup`, `evidence`, `highlights`. They were moved there
  *for* these two tools; with both gone, nothing calls them.
- **Ten MCP tools → eight**: the `research` and `agent` tools, their parameter types, their handlers,
  the `research_json`/`brief_json` projections, and their catalogue rows.
- **Two CLI commands removed**: `ferret research`, `ferret agent`.
- **`ferret-serve`**: the two routes, their OpenAPI entries, response-field lists and clamp rows.
- **Contract**: derived from 133 captures → **119**. Two type modules
  (`ferret-core/src/types/{research,agent}.rs`) and six enums disappear with them.
- **`WebferretServer`** loses its `config` field — it existed for these two tools' token budget and
  private-LAN policy, and a field nothing reads is storage kept on the strength of a guess.
- **Parity**: `parity/golden/{research,agent}/` and their fixtures deleted; the serve parity suite
  now compares against the reference **minus a named `REMOVED_TOOLS` list**, so the removal is a
  recorded decision rather than eleven hand-edited expected rows that stop noticing a twelfth change.

## Explicitly not covered

- **No replacement.** There is no "research lite" and no other tool taking the name. `search` and
  `fetch` remain, and combining them is a caller's job.
- **The archived records stay.** `openspec/changes/archive/2026-12-05-m7-research` and
  `...-m8-agent` remain as history: they record what was built and why, including the negative
  results. Deleting a capability does not delete the record of having built it.
- **`SearchService::raw_pool` stays**, with its doc comment updated: `bing_probe` uses it, and an
  unmerged per-engine view is the obvious shape for the next merge-on-URL reader.

## What this does not settle

The remaining derived code is unchanged by this change. It removes 3,845 + 1,907 lines of the most
explicitly transcribed code, which lowers the count; it does not make the rest original.
