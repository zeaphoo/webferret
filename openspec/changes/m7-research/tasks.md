# Tasks

## 1. Evidence first

- [x] 1.1 Eight research fixtures over the four question shapes, domain filters, standard depth
      and three refusals — `parity/fixtures/researches.json`
- [x] 1.2 `capture.mjs` learns the tool — 7 captured (one fixture, the empty question, is refused
      by the reference's CLI before the tool sees it, so it was dropped)
- [x] 1.3 **The captures are junk, and that is the finding**: every one returned decoy pages
      (`justfit.app`, `reddit.com/r/BingQuizAnswers`, `groups.google.com`) because the reference's
      engines answer this host with location spam. Shape is what can be compared; the report text
      cannot be
- [x] 1.4 Contract: ninth tool, **126 captures**
- [x] 1.5 `derive-contract.mjs` now refuses a half-finished capture set — see D7. Found because the
      first derivation ran after 2 of 8 captures and produced types narrower than the wire

## 2. Decomposition

- [x] 2.1 The four shapes, in precedence order — `the_four_shapes_are_told_apart_in_precedence_order`
- [x] 2.2 Templates per shape, with the fallback merged rather than replacing
      — `a_concept_question_gets_concept_templates`, `a_how_to_question_gets_task_templates`,
      `a_general_question_falls_back_to_clauses_and_phrases`
- [x] 2.3 The original question verbatim first, deduplicated case-insensitively
      — `the_original_question_is_always_the_first_sub_query`,
      `the_original_is_not_duplicated_case_insensitively`
- [x] 2.4 Comparison entities, with the trailing category noun stripped
      — `comparison_entities_strip_the_category_noun`

## 3. Ranking

- [x] 3.1 Merge on the normalised URL, highest score wins, engines accumulate
      — `merging_keeps_the_highest_score_and_counts_the_engines`
- [x] 3.2 Consensus boost by engine count, capped at 1.0
      — `consensus_raises_a_score_by_engine_count_and_caps`
- [x] 3.3 Authority and recency boosts, each with its own test
      — `authority_prefers_the_subject_s_own_domain`, `recency_applies_only_when_the_question_asks_for_it`
- [x] 3.4 Domain filters on label boundaries (`notexample.com` is not `example.com`)

## 4. Gates

- [x] 4.1 URL shape: homepage, SERP, LinkedIn, with `include_domains` exempting its own root
- [x] 4.2 Score floor: inert without a reranker, and documented as such
      — `the_score_floor_never_fires_on_a_rank_derived_score`
- [x] 4.3 Content gate: thin AND off-topic, with a fail-open
      — `a_long_page_survives_even_when_off_topic`, `a_short_on_topic_page_survives`

## 5. The brief and its report

- [x] 5.1 Boilerplate screening: photo credits, bylines, navigation chains
      — `a_photo_credit_is_not_a_key_finding`, `a_byline_strip_is_not_a_key_finding_but_a_sentence_opening_with_by_is`
- [x] 5.2 Cross-references from 3-word phrases two sources share
      — `cross_references_need_two_sources`, `a_cross_reference_can_be_high_confidence_with_three_sources`
- [x] 5.3 Gaps: uncovered sub-queries and uncovered named entities
      — `a_gap_is_reported_when_a_sub_query_is_barely_covered`, `an_entity_no_sub_query_covers_is_a_gap`
- [x] 5.4 Tradeoffs require an entity AND a comparison term in one sentence
      — `a_tradeoff_must_share_a_sentence_with_an_entity`
- [x] 5.5 One finding per source, deduplicated, index remapped to the full array
      — `an_unfetched_source_does_not_shift_a_finding_index`
- [x] 5.6 The renderer: quoted verdict, heuristic fallback, citations that resolve, injected
      markdown neutralised, empty sections absent
- [x] 5.7 Highlights index the fetched view — the reference's defect, reproduced and asserted
      — `highlights_are_one_based_into_the_fetched_view`

## 6. Wiring

- [x] 6.1 `ferret-research` crate; `SearchService::raw_pool` exposes per-engine results without
      the fusion research must not use
- [x] 6.2 Evidence: one quote per source, `sha1(url#offset)` citation id — the reference's scheme
- [x] 6.3 MCP tool + `ResearchParams`; CLI `ferret research` with every flag
- [x] 6.4 `ContentLevel::Shell` added source-derived: the captures never produced one, and
      research excludes shells by name

## 7. Two defects found and fixed

- [x] 7.1 **The cache stopped hitting silently under a held lock.** `PRAGMA busy_timeout = 5000`
      matches better-sqlite3's default, which the reference inherits; rusqlite's is 0
      — `the_busy_timeout_is_the_reference_s`, and 30 consecutive 16-thread runs plus 20 workspace
      loops are clean where the suite previously failed one run in seven
- [x] 7.2 **The contract could be derived from an incomplete capture set**
      — `assertCaptureComplete`, verified by listing a fixture with no golden and watching it refuse

## 8. Close-out

- [x] 8.1 Live run: `ferret research "what is a bloom filter" --depth quick` returns the full
      shape — report, brief, evidence with spans, citations, rejected sources with reasons
- [x] 8.2 `cargo test --workspace` — 515 tests
- [x] 8.3 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 8.4 `cargo run -q -p ferret-parity -- check` — 126 files
- [x] 8.5 `node parity/derive-contract.mjs --check`, `openspec validate --all`

## Outcome

Nine of ten tools, 126 captures.

The interesting part of this change is not the pipeline but the two things it caught. A cache that
silently stopped hitting when another connection held the lock — which in production means two
processes each doing their own searches instead of sharing an answer — turned out to be a missing
pragma the reference gets from its driver. And the contract pipeline happily derived types from a
third of a fixture set, which is how generated types come to be narrower than the wire with nothing
to say so.

The pipeline itself is a faithful port of about 1,300 lines of deterministic research logic:
decomposition, merge-and-re-rank, three gates, a brief with per-claim provenance, and a renderer
whose every citation resolves. Its report is not an answer and does not claim to be one.

Not ported and named: LLM sampling synthesis, a local model, the cross-encoder reranker,
`citation_graph`, and the `schema`/`stream`/`citation_format` inputs.
