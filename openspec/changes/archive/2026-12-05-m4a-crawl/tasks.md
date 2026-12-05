# Tasks

## 1. Evidence first

- [x] 1.1 A crawl fixture set, small on purpose
      — `parity/fixtures/crawls.json`, 5 entries; every captured page is a request to
      somebody's server
- [x] 1.2 `capture.mjs` learns the tool — `--tool crawl`, 5 captured, 0 failures
- [x] 1.3 The contract pipeline learns a fourth tool
      — `contracts/fields.md` gains a `crawl` section; `parity check` covers **84 captures**
- [x] 1.4 The generator's per-tool naming covers crawl, and two fields needed judgement
      — `CrawlOutput`/`CrawlPage`/`CrawlLink`; `pages[].evidence` forced optional (the
      reference declares it `evidence?:`), `pages[].content_completeness` named the same as
      fetch's because the capture proves the same three enum values
- [x] 1.5 An open set that looked closed
      — `pages[].evidence[].citation_id` is a truncated hash; 5 captures produced 5 distinct
      values and the enum heuristic could not tell that from a vocabulary, so it is recorded
      in `OPEN_SET_PATHS` with the reason

## 2. The traversal

- [x] 2.1 BFS and DFS over one frontier — `pop` by strategy; `the_strategies_the_port_lacks_name_themselves`
- [x] 2.2 Depth and page bounds, same-origin only, patterns — `run`
      — `include_and_exclude_patterns_are_regexes`, `an_unparseable_pattern_excludes_nothing`
- [x] 2.3 Two canonical forms, and the difference between them
      — `the_two_canonical_forms_differ_where_it_matters`, `fragments_are_not_page_identity`
- [x] 2.4 `origin_of` keeps the port — `the_origin_includes_the_port`
- [x] 2.5 Link edges as `from`/`to`, canonicalised — live: `--extract-links`

## 3. Politeness

- [x] 3.1 `robots.txt` parsed with the reference's precedence: longest rule wins, `Allow`
      wins a tie — `the_longest_rule_wins`, `allow_wins_a_tie`
- [x] 3.2 Only the `*` agent block counts, which is the reference's behaviour
      — `a_named_agent_block_is_not_ours`
- [x] 3.3 `Crawl-delay` honoured as a per-host interval, and the check happens *before* the
      request — `run`
- [x] 3.4 A missing or nonsense robots.txt allows everything
      — `an_empty_disallow_means_everything_is_allowed`, `a_nonsense_document_is_harmless`

## 4. What the comparison exposed

- [x] 4.1 The captured crawls do not reproduce, and the cause was in `fetch`: links were
      sorted alphabetically instead of kept in document order, and in-page anchors were
      dropped — `javascript_links_are_skipped_and_anchors_are_kept`
- [x] 4.2 Links come from the article, not the whole document
      — after the fix, the Rust Book chapter overlap is **11 of 11**: every link the
      reference reports, this port reports, plus eleven more from the page's own table of
      contents
- [x] 4.3 The remaining difference recorded rather than chased: this port's content
      extraction keeps more of a page, so a crawl discovers more links. `crawl_parity`
      compares the seed and the captured page subset and prints the count difference with
      its cause

## 5. Wiring

- [x] 5.1 The MCP tool, with the strategy as a string the tool explains
- [x] 5.2 `ferret crawl <url> --max-depth --max-pages --strategy --extract-links --json`
- [x] 5.3 Unimplemented strategies name themselves and what works
      — live: `--strategy sitemap` returns a notice, no pages, no error

## 6. Close-out

- [x] 6.1 `cargo test --workspace` — 384 tests
- [x] 6.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 6.3 `cargo run -q -p ferret-parity -- check` — 84 files
- [x] 6.4 `node parity/derive-contract.mjs --check`
- [x] 6.5 `openspec validate m4a-crawl`

## Outcome

`crawl` exists with BFS/DFS, bounds, same-origin, patterns, robots.txt and link edges.
Sitemaps, conditional requests, per-page evidence and token budgets do not, and say so.

The crawl comparison did not pass on the first run, and that was the valuable part: the
cause was not in the crawler at all but in `fetch`, whose link list was alphabetically
sorted and dropped in-page anchors. Both are fixed, and the captured keep-rate went from
"a different set" to "every link the reference reports, plus eleven the reference's
extraction drops".
