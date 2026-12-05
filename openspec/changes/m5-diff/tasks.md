# Tasks

## 1. Evidence first

- [x] 1.1 A diff fixture set that carries its own inputs
      — `parity/fixtures/diffs.json`, 6 entries of inline markdown: a diff over fetched pages
      would test the pages
- [x] 1.2 `capture.mjs` learns the tool — `--tool diff`, 6 captured, 0 failures
- [x] 1.3 The contract pipeline learns a fifth tool — `parity check` covers **90 captures**
- [x] 1.4 `DiffChangeType` becomes a closed set, and the generator names crawl's and diff's
      roots — `Added`/`Removed`/`Modified`

## 2. The engine

- [x] 2.1 Packed LCS table and the backtrack — `edit_script`
- [x] 2.2 Deletions before insertions within a run
      — `normalize_edit_order`; without it a diff rendered `+new` above `-old`, and
      `a_modified_line_and_an_addition` is the fixture that caught it
- [x] 2.3 Pairing delete and insert runs into `modified`
      — `a_removal_with_nothing_to_pair`, `a_modified_line_and_an_addition`
- [x] 2.4 Character cost counts both sides — `total_changed_chars == 25` for one modified
      line plus one addition
- [x] 2.5 Unified rendering: two lines of context, a group split past four unchanged lines,
      trailing context trimmed — `distant_changes_get_their_own_groups`,
      `two_nearby_changes_share_a_group`
- [x] 2.6 Hunk output with `change_type` — `hunks_name_their_change_type`
- [x] 2.7 Word granularity re-tokenises and keeps whitespace runs
      — `word_tokenising_keeps_whitespace_runs`,
      `word_granularity_does_not_change_the_unified_diff`
- [x] 2.8 An identical pair carries no diff document at all
      — `an_identical_pair_has_no_diff_at_all`
- [x] 2.9 `section` names itself — `the_section_granularity_names_itself`

## 3. Wiring

- [x] 3.1 The MCP tool, with sides from inline markdown or a cached URL
- [x] 3.2 `ferret diff --old … --new …` and `--old-url`/`--new-url`
- [x] 3.3 A cache miss names the command that fills it

## 4. Measured

- [x] 4.1 All six captures compared **in full, offline**
      — `the_captured_diffs_reproduce_exactly`, asserting that all six ran: a test that
      silently skips a fixture reads exactly like one that passes

## 5. Close-out

- [x] 5.1 `cargo test --workspace` — 396 tests
- [x] 5.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 5.3 `cargo run -q -p ferret-parity -- check` — 90 files
- [x] 5.4 `node parity/derive-contract.mjs --check`
- [x] 5.5 `openspec validate m5-diff`

## Outcome

Six of six captures reproduce byte for byte, and this is the first comparison in the project
that needs no network: the fixtures carry their own inputs, so a difference is a defect in
the engine rather than a page that moved.

One defect was found by the comparison and not by reading: the edit script emitted insertions
before deletions within a run, so the rendered diff showed `+line TWO` above `-line two`. The
reference normalises the order; the port now does too.

Not ported and named: `granularity: section`, the line and token caps with their `truncated`
flag and approximate summary, and the `content_hash` shortcut on the old side.
