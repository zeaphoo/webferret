# Tasks

Every task names the command or test that proves it done. Offline-checkable work comes
first.

## 1. The router

- [x] 1.1 A pattern wrapper that is case-insensitive by default and case-sensitive on
      request, because the reference's intent words use `/i` and its token families do
      not — `a_case_sensitive_pattern_ignores_lowercase` in `patterns.rs`
- [x] 1.2 Port the classifier in the reference's order
      — `a_paper_signal_wins_over_everything`, `a_hard_code_signal_is_code`,
      `a_language_token_alone_is_not_code`, `a_docs_phrase_routes_to_docs`
- [x] 1.3 Port the strict/broad error-token split
      — `ordinary_acronyms_are_not_errors`, `genuinely_error_shaped_tokens_are_errors`,
      `the_broad_family_finds_quotable_tokens`
- [x] 1.4 An error token suppresses `docs` and does not promote `code`
      — `an_error_token_suppresses_docs_rather_than_promoting_code`
- [x] 1.5 Port all fifteen date forms with an injectable clock
      — `a_year_range_is_inclusive`, `a_reversed_range_is_not_a_range`,
      `relative_dates_use_the_injected_clock`, `today_and_yesterday_are_single_days`
- [x] 1.6 Date bounds travel to the engines as request filters
      — `EngineQuery::from_date`/`to_date`, applied by `hn-algolia`, `stackoverflow`,
      `semantic-scholar`, `lobsters`, `arxiv`

## 2. The pools

- [x] 2.1 Six pools with the reference's weights, quality tiers and flags
      — `crates/ferret-search/src/verticals.rs`
- [x] 2.2 A secondary engine cannot outweigh a primary one, and is damped in fusion
      — `a_secondary_engine_never_outweighs_a_primary_one`, `EngineEntry::effective_weight`
- [x] 2.3 An opt-in engine never runs unless named
      — `select_engines` in `orchestrator.rs`, `no_pool_names_an_engine_that_is_not_built`
- [x] 2.4 A pool may only name an engine this build actually has, and the engines it
      lacks are listed with reasons
      — `every_pooled_engine_has_an_adapter` (in the CLI, where the adapters live),
      `DECLARED_NOT_BUILT`

## 3. The engines

- [x] 3.1 Discussion feeds: `hn-algolia`, `lobsters`
      — `hn_hits_map_to_results`, `lobsters_accepts_both_payload_shapes`
- [x] 3.2 Code and questions: `stackoverflow`, `devdocs`
      — `stackoverflow_items_map_to_results`, `devdocs_answers_from_its_catalogue_without_a_request`
- [x] 3.3 Reference docs: `mdn` — `a_relative_document_path_is_made_absolute`
- [x] 3.4 Registry: `crates-io` — `a_crate_becomes_a_registry_link`
- [x] 3.5 Literature: `arxiv`, `semantic-scholar`, `openalex`, `dblp`, `openreview`
      — `arxiv_reads_atom_xml`, `dblp_handles_a_single_hit_object`,
      `openalex_reconstructs_an_abstract_from_its_inverted_index`,
      `openreview_unwraps_the_value_objects`
- [x] 3.6 News: `bing_news`, including the four markup variants
      — `both_news_markup_variants_parse`, `a_b_algo_item_is_a_fallback_not_a_miss`
- [x] 3.7 A malformed payload is one engine's failure, never a crash
      — `malformed_payloads_are_empty_not_fatal`

## 4. Measurement

- [x] 4.1 The two disagreements this change exists for agree
      — `t01` 4/4 engines, `m01` 5/5 engines, both `ok` in `live-parity-run.md`
- [x] 4.2 Full run, `--repeat 3` — 10 agreed of 19, up from 6
- [x] 4.3 Classify what is left: still the reference being served decoys, not routing
      — design D6

## 5. Close-out

- [x] 5.1 `cargo test --workspace`
- [x] 5.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 5.3 `cargo run -q -p ferret-parity -- check` — shape parity must not regress
- [x] 5.4 `node parity/derive-contract.mjs --check`
- [x] 5.5 `openspec validate m3-intent-verticals`

## Outcome

`t01` and `m01` agree, with the same engine-name sets the reference reports: four for a
news query, five for a code query. Overall agreement went from 6 of 19 to 10 of 19.

The nine remaining disagreements are unchanged in kind: the reference receiving decoys
where this port returns results, and **reason labels** differing when both sides report
`failed`. The labels are a separate defect — `off_query` versus `some_engines_failed` for
the same outcome — and belong to the next change rather than this one.

Four corrections came out of the work, all recorded in `design.md` §"What the work
found":

1. `bing_news`, not `bing-news`: the file name and the reported name differ.
2. `github-code` is token-gated, so the reference's token-free code pool has five engines,
   not six. Adding it would have made the port dispatch one engine too many.
3. The pools' real weights are not what the reference's comments suggest — `mdn` is 0.3
   and secondary in `code`, not a primary.
4. A pool naming an engine with no adapter silently dispatches fewer engines and nothing
   fails. A test now makes that impossible.
