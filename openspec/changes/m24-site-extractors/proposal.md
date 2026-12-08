# Proposal — m24: site extractors

## Why

Readability finds the largest text block on a page. On GitHub, Stack Exchange, documentation sites,
Reddit, YouTube and Amazon that block is the frame around the content: a file tree, a vote widget, a
navigation column, a player. The reference has shipped per-site extractors for exactly these shapes
for years, and the gap is visible in every fetch of a GitHub blob or a Stack Exchange thread.

## What Changes

- A site-extractor layer in `ferret-fetch` (`crates/ferret-fetch/src/site/`), run before readability
  inside `extract::extract`, so `fetch`, `extract`, `crawl` and the page reader share it.
- Ten shapes: `github` (issue/PR, blob, repository), `stackexchange`, `mdn`, `docusaurus`, `mkdocs`,
  `sphinx`, `gitbook`, `reddit`, `youtube`, `amazon`.
- `extract mode=site`: `data = {extractor, title, record}`, with a miss and a block answered by name.
- `fetch.extractor`: `site:<name>` when a site shape produced the markdown, absent otherwise.
- A hit scopes `links` and `images` to the region the markdown came from.

## What is NOT covered

- **Second requests.** No GitHub raw-file fallback and no caption fetch: this layer makes none.
- **Rendered markup.** Modern Reddit's client renders the thread in JavaScript; the extractor
  declines and the browser rung is the answer.
- **Comment trees.** Reddit replies are flattened and ordered by score.
- **Plugins.** The list is compiled in; a runtime registry is a separate feature with its own trust
  story.
- **Models and prose heuristics.** Every field comes from an element or a JSON key.

## Accountability

- **Snapshot regression**: unchanged. `extractor` is optional and absent on every existing capture.
- **Tests**: 28 in `crates/ferret-fetch/src/site/tests.rs` — one per shape, plus host traps, block
  pages, ordering, caption-URL filtering, and the pipeline's `site:<name>` marker.
