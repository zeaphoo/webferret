# Tasks

## 1. Evidence first

- [x] 1.1 Eleven fixtures over stats, query, URL pattern, limit, filters, clear, change check,
      token budget, hybrid and no-match — `parity/fixtures/caches.json`
- [x] 1.2 `capture.mjs` learns the tool — `--tool cache`, 10 captured
- [x] 1.3 One capture was **abandoned, not adjusted**: `mode=hybrid` timed out at 180 s with no
      output because the reference downloads its ONNX model inside the request (D-2). The
      fixture was removed and the reason recorded in the proposal rather than a shorter timeout
      being chosen to produce a file
- [x] 1.4 The first URL-pattern fixture returned nothing — `normalizeUrl` strips `www.` — so the
      fixture was corrected and the trap is now a unit test
- [x] 1.5 Contract: seventh tool, **106 captures**; `changes[].error` and `changes[].current_hash`
      forced optional (the captures only ever saw the CLI's no-router path), `changes[].
      previous_hash`, `changes[].diff_summary` and root `cleared` added as source-derived

## 2. The store's filter

- [x] 2.1 `Filter` — query, GLOB, since, intersecting
      — `a_pattern_matches_the_normalised_url_not_the_raw_one`
- [x] 2.2 `sanitize_fts_query` ported: plain words pass, punctuation is quoted, reserved words
      stay reserved — `a_query_full_of_fts_syntax_is_still_a_query`,
      `a_query_that_is_only_operators_is_an_error_not_an_empty_answer`
- [x] 2.3 `query_content` now ANDs, which is the reference's cache semantics
      — `the_query_is_and_ed_unlike_find_similar`
- [x] 2.4 `cache_stats` — characters not disk bytes, six-decimal rounding, `""` for an empty
      store — `stats_round_the_same_way_the_reference_does`,
      `an_empty_store_reports_empty_strings_not_nulls`
- [x] 2.5 `clear_filtered` — `a_filtered_clear_reports_what_it_removed`

## 3. Change detection

- [x] 3.1 `change_summary` — the global min, in lines, with the 5000-line cap
- [x] 3.2 `compare_change` takes the old values as arguments, because the re-fetch writes
- [x] 3.3 Status counts as much as the body: 200 → 404 with an identical body is a change

## 4. Tokens

- [x] 4.1 cl100k with the vocabulary compiled in, not a character estimate
- [x] 4.2 `truncate_by_tokens` — sentence, then paragraph, then heading, each only past 70%,
      else a hard cut with a marker — `a_cut_prefers_a_sentence_boundary_in_the_last_third`,
      `a_boundary_in_the_first_third_loses_to_a_hard_cut`,
      `a_cut_falls_back_to_a_paragraph_then_a_heading`
- [x] 4.3 A budget is an upper bound, tested at four sizes
      — `the_budget_is_an_upper_bound_not_an_estimate`
- [x] 4.4 Bodies past the budget are emptied, not dropped
      — `bodies_past_the_budget_are_emptied_and_never_dropped`

## 5. The tool

- [x] 5.1 `ferret_fetch::cache_tool::run` — four verbs in the reference's precedence
- [x] 5.2 `CacheMode` — `hybrid` parsed, named, and fallen through
      — `a_hybrid_request_is_recognised_and_named`
- [x] 5.3 A disabled cache says so instead of answering empty
      — `a_disabled_cache_says_so_instead_of_answering_empty`
- [x] 5.4 MCP tool + `CacheParams`; the tool catalogue was stale at two of seven and now lists
      all seven with the count asserted

## 6. The CLI

- [x] 6.1 `ferret cache stats` now emits the contract's shape; the inspector's extra columns move
      to `ferret cache info`
- [x] 6.2 `search`, `clear`, `check-changes` added, each printing the tool's own envelope under
      `--json`
- [x] 6.3 `check-changes` re-fetches, against the reference's CLI which cannot (divergence D-5)

## 7. Close-out

- [x] 7.1 **Against the reference's own store**: copied `parity/.reference-baseline/cache.db` and
      ran this port's CLI against it — `c01`, `c02`, `c03`, `c04`, `c05`, `c09`, `c10`, `c11`
      reproduce **byte for byte**, which also demonstrates that a directory written by one
      implementation is read by the other
- [x] 7.2 `c07` matches on structure and differs by one token on the second body: ` ``` ` where
      the reference has ` ```rust `. Measured, recorded, not tuned away
- [x] 7.3 `c06` differs by design (D-5): the reference has no router, this port does
- [x] 7.4 `cargo test --workspace` — 430 tests
- [x] 7.5 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 7.6 `cargo run -q -p ferret-parity -- check` — 106 files
- [x] 7.7 `node parity/derive-contract.mjs --check`, `openspec validate --all`

## Outcome

The store is now a surface: seven of the reference's ten tools, 106 captures.

Seven of the eight non-destructive captures reproduce byte for byte from the reference's own
database, which is a stronger statement than shape parity — it says the two implementations read
one directory identically.

Two things are recorded rather than smoothed over. The token budget is off by one token on the
one capture that exercises it, because `magi-tokenizer`'s pretokenizer is not `gpt-tokenizer`'s;
the first body of the same capture is exact, so the divergence is measured at one token in 42,
not guessed at. And `check-changes` works in this port's CLI and does not work in the
reference's, which is divergence D-5: an omission reproduced would be a defect imitated.
