# Tasks — search enrichment

Each task names the command that proves it done. Offline-testable work comes first.

## 0. Contract additions

- [x] 0.1 `ferret-core`: `SearchDepth` and `TimeRange` enums with `parse`/`as_str`; extend
      `FetchFailedReason` with `blocked_by_challenge`, `http_status`, `error`; add optional
      `SearchResultItem.markdown_content`, `ExtractOutput.truncated`, `ExtractOutput.warnings`.
      — `cargo test -p ferret-core` (snapshot round-trip stays green; every new field is absent
      unless triggered).
- [x] 0.2 `docs/protocol.md`: the request-knob table, the `fetch_failed` value set, and the
      conditional `markdown_content` rule.
      — review; no executable check.

## 1. Search side (no fetch dependency)

- [x] 1.1 `ferret-search::filters`: host allow/deny with subdomain boundaries, exact phrase,
      inclusive date bounds, `time_range` resolution, ISO parsing.
      — `cargo test -p ferret-search filters::`.
- [x] 1.2 `SearchRequest` carries `include_domains`, `exclude_domains`, `exact_match`, `depth`;
      `filters()` builds the narrow list.
      — compiled by 1.3's tests.
- [x] 1.3 `assemble` retains filters before telemetry; a filtered-out set is `empty`/`no_results`.
      — `cargo test -p ferret-search orchestrator::tests::a_domain_filter…`
      `…a_filter_that_removes_everything…` `…an_exact_phrase…`.
- [x] 1.4 `ultra-fast`: cache hit → replay; miss → empty answer with a notice, no dispatch.
      — `cargo test -p ferret-search orchestrator::tests::an_ultra_fast_miss…`
      `…cache_tests::an_ultra_fast_hit…`.
- [x] 1.5 A narrowed call skips cache read and write; a replay applies the narrows.
      — `cargo test -p ferret-search cache_tests::a_narrowed_search…`.
- [x] 1.6 `DateHint` in a replayed payload is derived from the caller's bounds, as on a fresh call.
      — covered by 1.3's assertion path.

## 2. Reading side (`ferret-fetch`)

- [x] 2.1 `page_read::plan` and `validate_read`: tier × read × include-full × max-fetches.
      — `cargo test -p ferret-fetch --lib page_read::tests`.
- [x] 2.2 Passages: blank-line blocks, chrome exclusion, 500-char clip, character offsets, heading
      annotation.
      — `…page_read::tests::passages_carry_exact_character_offsets`, `…chrome_is_not_evidence`.
- [x] 2.3 Passage choice and evidence ranking; `score` is the result's relevance.
      — `…the_best_passage_prefers_query_terms…`, `…evidence_is_ranked…`.
- [x] 2.4 Failure marking and the timeout snippet fallback.
      — `…a_timeout_marks_the_page…`.
- [x] 2.5 Citations: one per result, `citation_id` only for a sourced URL.
      — `…a_citation_is_built_for_every_result…`, `…citation_id_is_stable…`.
- [x] 2.6 Budgets: evidence truncation/drop; aggregate markdown budget for
      `include_full_markdown`; `fetch_time_ms` accounting.
      — `…the_evidence_budget_is_an_upper_bound…`; the aggregate walk is
      `ferret_core::tokens::apply_aggregate_markdown_budget` (tested in `tokens`).

## 3. Other tools' budgets

- [x] 3.1 `fetch`: `max_tokens_out` truncates markdown after `max_chars`.
- [x] 3.2 `crawl`: aggregate budget across page bodies; rows are kept with empty bodies.
- [x] 3.3 `extract`: shape-aware `apply_budget`, `truncated` + `warnings` on the wire.
      — `cargo test -p ferret-fetch --lib extract_tool::tests`.

## 4. Surfaces

- [x] 4.1 MCP `SearchParams` gains the knobs; handler validates `read`, dates and the
      `time_range`/bound conflict, then runs the reading pass.
      — `cargo test -p ferret-mcp --test search_params`.
- [x] 4.2 CLI `search` gains the same flags, the same refusals, and the reading pass; `fetch`,
      `extract` and `crawl` gain `--max-tokens-out`.
      — `cargo build -p ferret-cli`; `ferret search --help`.
- [x] 4.3 REST: no code change — the body schema is generated from `SearchParams`, so the knobs and
      their types appear in `/openapi.json`; invalid values are `400 invalid_input` through the
      existing validation path.
      — `cargo test -p ferret-serve`.

## 5. Documentation

- [x] 5.1 `docs/spec/search-read.md`, `docs/spec/search-filters.md`, `docs/spec/README.md` index.
- [x] 5.2 `docs/spec/tokens.md` budget scope table; `docs/spec/extract-modes.md` budget section.
- [x] 5.3 `openspec/config.yaml` stage ledger + known-imperfect entry (no reranker; lexical
      passage choice).

## Gate

`cargo test --workspace` green, snapshot regression unchanged, `cargo clippy --workspace
--all-targets` clean.
