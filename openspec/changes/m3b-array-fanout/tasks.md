# Tasks

## 1. A query can be a list

- [x] 1.1 `normalize_queries`: trim, drop empties, de-duplicate case- and
      whitespace-insensitively keeping the first spelling — `a_query_list_is_trimmed_and_deduplicated`
- [x] 1.2 `display_query`: the response echoes the inputs joined by ` | `
      — `the_display_form_is_joined`
- [x] 1.3 `SearchRequest::over` derives the display query from the list so the two cannot
      disagree, and `dispatch_queries()` defaults a single-query call
      — `cargo test -p ferret-search`
- [x] 1.4 MCP `query` accepts `string | string[]` and the schema says so
      — the tool schema's `QueryInput` is `anyOf[string, array]`; verified against a live
      `tools/list` and `tools/call` over stdio
- [x] 1.5 An empty list is an input error, not an empty dispatch
      — `ferret search ""` exits 2

## 2. Fan out and fuse

- [x] 2.1 Dispatch every selected engine for every query, concurrently
      — `orchestrator::search` joins over the dispatch list
- [x] 2.2 Fuse each dispatch's lists, then fuse across dispatches by reciprocal rank with
      `k = 60` and renormalise against the best score
      — `merge_dispatches`; a single dispatch skips the second stage, as the reference does
- [x] 2.3 Results from different queries merge by URL and keep the best-ranked copy
      — `ferret search "sqlite wal mode" "postgres logical replication" --json`

## 3. Aggregate the way the reference does

- [x] 3.1 Telemetry keyed by engine: latencies and result counts summed, `error` winning
      over `ok`, first non-empty error kept — `assemble`
- [x] 3.2 `dedup_kept` counted against the final fused set
- [x] 3.3 `engines_used` derived from `dedup_kept > 0`, so an engine that fired and
      contributed nothing is not listed as a source
- [x] 3.4 `queries_executed` lists what was dispatched, excluding a dispatch no engine was
      reached for — `an_empty_answer_is_not_stored` covers the resting-engine case
- [x] 3.5 A dispatch whose engines all rested still reports its telemetry
      — same test

## 4. Variants

- [x] 4.1 The bare error token fires as its own dispatch
      — `an_error_query_gets_the_bare_token_and_nothing_else`
- [x] 4.2 Compound tokens are quoted, by shape and with no lexicon
      — `compound_shapes_are_recognised_without_a_lexicon`,
      `quoting_respects_word_boundaries`, `a_compound_token_keeps_its_original_case_when_quoted`
- [x] 4.3 An ordinary query fires nothing, and an already-quoted term is not re-quoted
      — `an_ordinary_query_gets_no_variant`, `the_variant_is_never_a_copy_of_the_original`
- [x] 4.4 An array call gets no variants; `images` gets none
      — `images_get_no_variants`, and the caller-supplied list is never extended
- [x] 4.5 Every variant that fires is reported in `query_understanding.rewrites`
      — live: `search "error[E0499] cannot borrow as mutable"` reports
      `queries_executed: [..., "E0499"]` and `rewrites: ["E0499"]`

## 5. Measure

- [x] 5.1 `parity live --repeat 3` — **13 agreed of 19**, from 12
- [x] 5.2 Confirm the variants helped rather than merely not hurting: several fixtures now
      report the same `off_query` on both sides because the bare-token dispatch found the
      same answer the reference found

## 6. Close-out

- [x] 6.1 `cargo test --workspace` — 346 tests
- [x] 6.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 6.3 `cargo run -q -p ferret-parity -- check`
- [x] 6.4 `node parity/derive-contract.mjs --check`
- [x] 6.5 `openspec validate m3b-array-fanout`

## Outcome

The tool surface now matches the reference's: `query` is `string | string[]`, an array is
fanned out and fused, and a single query can be asked twice when its shape warrants it.

The parity number moved 12 → 13, and the way it moved is the interesting part. It was not
the array path — the harness sends one query per fixture. It was the **error-token
variant**: `error[E0499] cannot borrow as mutable` now dispatches `E0499` alongside the
sentence, which is what the reference does, and several fixtures that disagreed because one
side's full-sentence dispatch found nothing now agree.

Six disagreements remain, all previously documented: two where the reference's guard fired
on a set ours received differently (`g04`, `g05`), and four known inversions where this port
returns results for a query the reference failed (`g03`, `r02`, `u01`, `u02`).

`r02` is a new one worth naming: the rare-term variant quotes `rrf_k`, and the quoted
dispatch returns results where the reference's returns nothing. That is the variant doing
its job and the reference's request being served differently — the same asymmetry that has
been the residual since `m1a`.
