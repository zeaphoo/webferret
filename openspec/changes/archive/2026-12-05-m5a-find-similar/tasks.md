# Tasks

## 1. Evidence first

- [x] 1.1 A fixture set over concept, URL seed, cache-only, web-only, domain filter and
      no-match — `parity/fixtures/similars.json`, 6 entries
- [x] 1.2 `capture.mjs` learns the tool — `--tool find-similar`, 6 captured, 0 failures
- [x] 1.3 The contract pipeline learns a sixth tool — `parity check` covers **96 captures**
- [x] 1.4 The generator learns that a path can mean two things
      — `TOOL_STRUCT_NAMES`; `results[]` was emitted as `SearchResultItem` inside
      find-similar's module, and `find-similar` is not a Rust module name
- [x] 1.5 An open set that looks closed, again — `evidence[].citation_id` joins
      `OPEN_SET_PATHS` alongside crawl's, for the same reason

## 2. Retrieval

- [x] 2.1 Key terms, in the reference's priority order and capped at 20
      — `the_title_comes_first`, `stopwords_are_not_terms`, `markup_is_not_words`,
      `terms_are_capped_and_deduplicated`
- [x] 2.2 The cache leg: an FTS5 expression from those terms
      — `the_fts_expression_is_an_or_of_clean_terms`; live: two cached pages found
- [x] 2.3 The web leg: an ordinary search, with the seed excluded
- [x] 2.4 Fusion by reciprocal rank, raw score
      — `a_page_found_by_both_legs_outranks_one_found_by_either`,
      `the_score_is_the_raw_fused_signal`
- [x] 2.5 `source` and `match_signals.fts5_rank` per result
      — `a_cache_result_carries_its_rank` (as `the_score_is_the_raw_fused_signal`),
      `a_search_only_result_has_no_fts5_rank`
- [x] 2.6 Domain filters after fusion — `domain_filters_apply_to_both_sides`,
      `an_exclude_filter_wins`
- [x] 2.7 `method` names the strongest leg — `the_method_names_its_strongest_leg`
- [x] 2.8 `cold_start` names its causes — `a_thin_cache_says_so`, `a_weak_top_match_says_so`

## 3. Wiring

- [x] 3.1 The MCP tool
- [x] 3.2 `ferret find-similar <url-or-concept> --limit --no-cache --no-web --domains --json`

## 4. Close-out

- [x] 4.1 `cargo test --workspace` — 412 tests
- [x] 4.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 4.3 `cargo run -q -p ferret-parity -- check` — 96 files
- [x] 4.4 `node parity/derive-contract.mjs --check`
- [x] 4.5 `openspec validate m5a-find-similar`

## Outcome

Two legs of the reference's three, with the third's absence reported the way the reference
reports it: `embedding_available: false` and a `cold_start` advisory. The score arithmetic is the
reference's — raw fused signal, `1/61` for a single top hit, not `1.0` — and that is the one place
where being consistent with the rest of this project would have been wrong.

Live: a cache-only concept query over two fetched Postgres pages returns `method=fts5`,
`cache_hits=2`, scores `0.01639` and `0.01613`, with `fts5_rank` on each and the advisory naming
the missing embedding index.

Not ported and named: the embedding leg, per-result `evidence[]`, `mode: crawl-rank`, the
threshold and token budgets, and the cold-start cache seeding.
