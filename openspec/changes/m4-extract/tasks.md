# Tasks

## 1. Evidence first

- [x] 1.1 A fixture set for `extract`, covering only the modes this change implements
      — `parity/fixtures/extracts.json`, 8 entries
- [x] 1.2 `capture.mjs` learns the tool — `node parity/capture.mjs --tool extract`,
      8 captured, 0 failures
- [x] 1.3 `derive-contract.mjs` and the generator learn a third tool
      — `contracts/fields.md` gains an `extract` section; the struct-prefix table in
      `gen-types.rs` is a per-tool lookup rather than a two-way `if`
- [x] 1.4 The generator stops inventing structs for a union-typed field
      — `PRUNED_SUBTREES`; without it the output had `pub Chapter 29: Logical Replication`
      as a Rust field and declared `ExtractData` twice
- [x] 1.5 `ExtractMode` becomes a closed set — `mode` is in `contracts/enums.md`, so the
      enum test required it: three captured values, three source-derived
- [x] 1.6 The shape check covers the new captures — `parity check`: **79 files, 0 failures**

## 2. The extraction

- [x] 2.1 `metadata`, with the reference's fallback chains
      — `metadata_reads_every_field_the_reference_reads`
- [x] 2.2 JSON-LD flattened out of arrays and `@graph`, a broken block skipped
      — `jsonld_is_flattened_and_a_broken_block_is_skipped`
- [x] 2.3 `selector`: one is a string, many are an array, an invalid selector is reported
      — `a_single_selector_answers_a_string_and_many_answer_an_array`,
      `an_invalid_selector_is_reported_not_silently_empty`
- [x] 2.4 `tables`: chrome, nested scoping, layout and wrapper detection, `col_N` names
      — `tables_skip_chrome_layout_and_wrapper_tables`
- [x] 2.5 A page with no tables reports the reference's message
      — `a_page_with_no_tables_reports_the_reference_message`
- [x] 2.6 The three unimplemented modes name themselves
      — `the_unimplemented_modes_say_which_one_they_are`

## 3. Wiring

- [x] 3.1 `raw_html` travels with the fetch outcome
      — the first working version answered `{}` for every page because it read markdown
- [x] 3.2 The cache stores the markup, so a cache hit can be extracted
- [x] 3.3 `fetch`'s `url` is the URL after redirects
- [x] 3.4 The MCP tool — `tools/list` reports `extract`, `fetch`, `search`
- [x] 3.5 `ferret extract <url> --mode … [--css-selector …] [--multiple] --json`

## 4. Measured

- [x] 4.1 A comparison against every captured extraction
      — `the_captured_extractions_reproduce`: **7 of 8 byte-for-byte**, the eighth skipped
      because the page could not be read

## 5. Close-out

- [x] 5.1 `cargo test --workspace` — 370 tests
- [x] 5.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 5.3 `cargo run -q -p ferret-parity -- check` — 79 files
- [x] 5.4 `node parity/derive-contract.mjs --check`
- [x] 5.5 `openspec validate m4-extract`

## Outcome

The third tool, and the first whose contract was captured by the change that implements it
rather than inherited from the baseline. Seven of eight captured extractions reproduce
byte for byte on a re-read.

Three fixes were needed to get there and all three were invisible from outside: extraction
needs the page's markup (the first run answered `{}` for every page because it was reading
markdown), the cache has to store that markup for a cache hit to work, and `fetch`'s `url`
was the requested URL instead of the one after redirects.

Three modes of six. The other three answer with a notice naming themselves, and the table
salvage heuristics are recorded as not ported rather than approximated.
