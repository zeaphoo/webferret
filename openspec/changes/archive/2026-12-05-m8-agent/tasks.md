# Tasks

## 1. Evidence first

- [x] 1.1 Seven fixtures: keyword plan, seed URLs, a URL in the prompt, two refusals, a loopback
      seed, and a run where every fetch fails
- [x] 1.2 `capture.mjs` learns the tool, and learns **per-fixture environment pins** — see D4: the
      reference's default reranker is `onnx`, and the first capture batch silently included a 86 MB
      model download and its relevance filtering
- [x] 1.3 Recaptured with `WIGOLO_RERANKER=none`, the only configuration this build represents
- [x] 1.4 Contract: tenth tool, 126 → **133 captures**
- [x] 1.5 `a07-partial-fail` added specifically to capture `warning`, which no earlier fixture
      produced (a page budget of one plus a dead seed)

## 2. Shared code, moved rather than copied

- [x] 2.1 `highlights` → `ferret-search/highlights.rs` (with its tests); `ferret-research`
      re-exports it and no call site changed
- [x] 2.2 `evidence` → `ferret-search/evidence.rs`, now with the usefulness filter from the
      reference's `evidence.ts` — a correction toward the reference for research too
- [x] 2.3 `dedup` → `ferret-search/dedup.rs`; the boosts stay in research where the reference keeps
      them
- [x] 2.4 One JSON projection for evidence, used by research's and the agent's replies
      — `evidence::EvidenceItem::to_json`

## 3. The agent

- [x] 3.1 Relevance pre-filter: wrappers, blocklist, label-boundary subdomains
      — `a_duckduckgo_redirect_is_not_a_page_but_a_duckduckgo_search_page_is`,
      `a_blocklisted_host_and_its_subdomains_are_dropped`
- [x] 3.2 Planner: four query shapes, URL extraction, the raw-prompt fallback
      — `a_longer_prompt_gets_halves_pairs_and_key_terms`,
      `a_prompt_that_still_has_one_content_word_is_not_searched_verbatim`
- [x] 3.3 The agent's rank hook, ported with both registries
      — `a_brand_host_is_demoted_to_a_fifth`,
      `mdn_element_pages_are_demoted_only_for_a_database_query_in_the_code_vertical`,
      `a_dictionary_host_is_demoted_only_when_the_query_carries_an_error_token`
- [x] 3.4 Executor: searches concurrently, merges, re-ranks, fetches within budget, never returns
      `Err` (a failed run is an outcome the steps explain)
- [x] 3.5 Fallback synthesis: the listing, the counted attempt, the "no data" sentence
- [x] 3.6 Evidence before bodies are cleared; the envelope order (evidence → sources → prose)
      — `evidence_is_built_before_the_bodies_are_cleared`,
      `the_envelope_drops_evidence_before_sources_and_sources_before_prose`
- [x] 3.7 MCP tool + `AgentParams`; CLI `ferret agent` with `--urls`, `--max-pages`, `--max-time`,
      `--schema`, `--max-tokens-out`, `--include-full-markdown`

## 4. What the tool refuses, and why that is the feature

- [x] 4.1 `schema` → free text plus a `warning` naming `extract --mode schema` (D2)
- [x] 4.2 `citation_format` other than `numbered` → refused by name (D6)
- [x] 4.3 `stream` → accepted and ignored, said in the description (D6)
- [x] 4.4 Limits refused, not clamped, with the reference's sentences
      — `the_captured_refusals_are_this_ports_refusals`

## 5. Three defects found and fixed

- [x] 5.1 **`evidence[].score` typed integer by seven keyless captures** — `JSON.stringify(1.0)` is
      `1`, and the reference's reranked path emits a float (D7)
- [x] 5.2 **Derived samples were unioned across tools**, so `agent`'s `warning` row showed
      `search`'s sample (D8). Fixed per tool, with the union kept
- [x] 5.3 **`FERRET_FETCH_ALLOW_PRIVATE` was named in a refusal hint and read by nothing** (D10)
      — `a_private_lan_address_is_opt_in`

## 6. Close-out

- [x] 6.1 `agent_parity.rs` — 2 refusals, 4 plan steps, 1 warning + stand-in sentence, and all seven
      captures' `sampling_supported`, all offline by value, counts asserted
- [x] 6.2 Live run: `ferret agent "what is a bloom filter" --max-pages 2` returns two sources, one
      evidence item, four steps and the fallback listing
- [x] 6.3 `cargo test --workspace` — 551 tests
- [x] 6.4 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets` — 0
- [x] 6.5 `cargo run -q -p ferret-parity -- check` — 133 files
- [x] 6.6 `node parity/derive-contract.mjs --check`, `openspec validate --all`

## Outcome

Ten of ten tools, 133 captures.

The tool that needed a language model most is the one that had to be most careful about not
pretending to be one. What it does instead is what the reference does for a client without sampling:
gather, count, quote, and say which rung of the ladder answered.

Three defects came out of building it, and the pattern is worth noting: two were *the capture being
believed too literally* (an integer that is really a float; a sample shown for the wrong tool) and one
was *a hint promising something the program did not do*. None of them would have shown a symptom in
this port's own tests. The captures and the contract are what found them.
