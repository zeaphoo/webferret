# Tasks

## 1. Establish what is actually wrong

- [x] 1.1 Read the per-engine telemetry for the fixtures the previous change blamed on
      "labelling", and find that the labels agreed — design D1
- [x] 1.2 Find a case where both sides had results and count what each kept
      — `error[E0499] cannot borrow as mutable`: reference 10 → 2, port 10 → 0

## 2. Port the set test

- [x] 2.1 Normalisation: NFKC, case, ß, ı, per-script diacritic folding, Arabic and
      Hebrew optional marks — `diacritics_fold_on_both_sides`
- [x] 2.2 Query tokens: symbols, unspaced-script bigrams, stopwords in six languages,
      the one-or-two-letter fallback — `han_text_is_matched_on_bigrams`,
      `short_tokens_only_match_whole_words`
- [x] 2.3 Token matching: numeronyms, one-slip tolerance, no substitution
      — `a_numeronym_matches_its_expansion`, `a_one_letter_slip_still_touches`,
      `a_substituted_letter_does_not_touch`
- [x] 2.4 The set judgement: minimum size, top-three exemption, 20% share
      — `a_two_result_set_is_never_judged`, `a_top_three_hit_keeps_the_whole_set`,
      `one_relevant_result_in_ten_is_off_query`
- [x] 2.5 Text the set is judged on: title, snippet, joined hyphens and URL
      — `the_url_is_part_of_the_text`, `a_hyphenated_compound_also_matches_joined`
- [x] 2.6 Script filtering, both directions
      — `a_query_in_a_script_the_set_does_not_use_is_not_counted`,
      `a_wholly_non_latin_query_with_wholly_latin_results_is_incoherent`

## 3. Wire it in

- [x] 3.1 Replace the per-result filter in `assemble` with the set judgement
      — `cargo run -q -p ferret-parity -- check` stays green, results keep their fields
- [x] 3.2 Clearing versus flagging: measure both, keep the one that agrees
      — 12 of 19 versus 6 of 19; design D5
- [x] 3.3 `is_decoy` asks the set question too, so the adapter and the pool cannot
      disagree — the retry path in `bing.rs`
- [x] 3.4 The retry keeps the better attempt instead of the last one — `bing.rs`

## 4. Measure

- [x] 4.1 `parity live --repeat 3` — 12 agreed of 19, from 10
- [x] 4.2 Classify the seven: upstream SERP variance, not the guard — design D6

## 5. Close-out

- [x] 5.1 `cargo test --workspace` — 335 tests
- [x] 5.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 5.3 `cargo run -q -p ferret-parity -- check`
- [x] 5.4 `node parity/derive-contract.mjs --check`
- [x] 5.5 `openspec validate m3a-off-query-set`

## Outcome

12 of 19, from 10. Three things came out of it that were not the stated goal:

- The previous change's "labelling defect" reading was wrong, and the per-engine telemetry
  is what showed it. Corrected in D1 rather than in the archived change.
- `is_decoy` was asking the wrong question and the retry returned the wrong attempt, so a
  good answer could be replaced by an empty one. Both fixed, neither visible from outside
  before the set guard existed.
- The reference's guard clears results in code and sometimes delivers them anyway in
  output. Both readings were implemented; clearing agreed with the reference on 12
  fixtures and keeping on 6, so clearing is what ships, with the measurement in the
  comment so it is not re-litigated.
