# `extract`: three modes, captured before written

## Why

`extract` is the fourth of the reference's ten tools and the first one whose payload this
project had no evidence for. The baseline capture covered `search` and `fetch` only, so
`extract` — like `crawl`, `diff`, `watch` and the rest — has been a known gap with no
contract behind it.

The rule this project started with is that parity is measured rather than claimed. So this
change captures the reference's `extract` **first**, derives its contract from those runs,
and only then implements it. Three of the reference's six modes are in scope: `metadata`,
`selector` and `tables`. The other three need machinery that does not exist yet, and
capturing them would put paths in the contract with nothing behind them.

## What changes

- **A fixture set and 8 real captures** (`parity/fixtures/extracts.json`,
  `parity/golden/extract/`), covering metadata on three kinds of page, tables on three
  (including one with none), and a selector that matches once and one that matches twice.
- **The contract pipeline learns a third tool**: `contracts/fields.md` gains an `extract`
  section, and the shape check covers 79 captures instead of 71.
- **`contracts/enums.md` gains `extract.mode`**, which by the project's own rule means an
  enum is owed — `ExtractMode`, with the three captured values and the three
  source-derived ones.
- **The tool**: `metadata` (11 fields plus JSON-LD), `selector` (CSS, single or many),
  `tables` (chrome, nested-table, layout and wrapper defences), on MCP and as
  `ferret extract`.

## What is explicitly NOT covered

- **`mode: schema`**, the JSON-Schema extractor: 499 lines of fuzzy field matching plus an
  LLM fallback. It answers with a notice naming itself.
- **`mode: structured`**: definition pairs, key-value pairs, chart hints, and the
  comparison-grid detection that feeds them.
- **`mode: brand`**: logo, palette and fonts with provenance. 1235 lines on its own.
- **The table salvage heuristics**: rank-ordinal listings, interleaved multi-row records,
  sparse-grid detection. The port drops a single-column run-on table instead of salvaging
  it as list rows, because a half-port of those heuristics produces tables that look
  structured and are not.
- **`max_tokens_out` budget clamps** and the `truncated`/`warnings` pair that reports them.
- **The HTML input form** (`html` instead of `url`). The reference accepts a caller-supplied
  document; this port reads from a URL, which is the path the capture exercises.

## Parity layer this change is accountable for

**Shape parity**, over a contract this change is the first to derive. The check goes from
71 to 79 captures, and 7 of the 8 reproduce byte for byte on a re-read.

A note on why that claim is careful: the comparison test needs the network and the page,
so it is `#[ignore]`d and reports which fixture differed. A page that changed since the
capture will differ, and the honest answer to that is to say so rather than to loosen the
comparison until it passes.
