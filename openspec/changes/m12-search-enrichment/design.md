# Design — search enrichment

## The shape: three layers, one dependency direction

```
ferret-core      SearchDepth, TimeRange, FetchFailedReason, markdown_content
ferret-search    filters, depth/cache behaviour                 (no fetch dependency)
ferret-fetch     page_read: passages -> evidence -> citations   (mutates core's SearchOutput)
surfaces         ferret-mcp handlers, ferret-cli                (call both, in order)
```

The split is not cosmetic. `crates/ferret-search/tests/dependency_graph.rs` asserts that
`ferret-search` cannot depend on `ferret-fetch`, and that test must keep passing. Reading is a
different tier with a different budget and different failure modes; the dependency edge is the only
enforceable way to say so. The reading module takes `&mut SearchOutput` (a core type) and
`&Fetcher`, so it needs no search types.

## Depth is request-side

`SearchDepth` is a `serde`/`schemars` enum but not a wire output field. It lives in
`ferret-core::enums` because three surfaces (`mcp`, `cli`, `serve` through the MCP schema) must
accept the same spelling, and because a string compared in three places is how tiers drift.

- `UltraFast` short-circuits before engine selection: store hit → `replay`, miss → `cache_miss`.
  It never dispatches, so its telemetry is empty and its status comes from the replay.
- `Fast` keeps the old path exactly: no reading, `fetch_time_ms: 0`. The dependency test plus the
  orchestrator's `fetch_time_ms` assertion pin it.
- `Balanced` is the dispatch path. Reading happens only when asked.
- `Deep` is `Balanced` plus an implied read; the plan is decided in `ferret-fetch`, not here.

## Filters: after fusion, before counting

Applying narrows before fusion would change the engines' vote; applying them after truncation
would report counts for an answer the caller did not receive. So the order is:

```
merge -> retain(accepts) -> kept/telemetry -> status -> truncate
```

`dedup_kept` therefore counts surviving URLs, and an engine whose results were all filtered is not
in `engines_used` — which is the honest reading of "who ended up in the answer".

A filter that removes everything yields `Empty`/`NoResults` even if an engine failed. Otherwise a
narrow would be able to manufacture a "the web is down" verdict.

## The cache rule

The answer cache is keyed by the query hash. A narrowed answer stored under that key would replay
as the whole answer, so:

- a narrowed call **skips the read** (it wants the full web, not a truncated cached slice) and
  **does not write**;
- a replay applies the current call's narrows, which is correct precisely because the cache only
  ever holds unfiltered answers;
- `ultra-fast` is cache-only, so its miss path returns an empty answer with a notice instead of
  dispatching.

`force_refresh` keeps its existing meaning and applies to all non-ultra tiers.

## Passages and offsets

Blocks are split on blank-line runs, not lines: a paragraph is the unit a reader can quote. Each
block stores **character** offsets into the source markdown, because the response is JSON and a
CJK page has three-byte characters. The end offset is derived from the clipped text (500 chars) so
`source_span` always addresses exactly `excerpt`.

Heading annotation walks the blocks and keeps the last single-line `#`-prefixed block as the
current heading. A heading with no blank line after it is not treated as a heading; it becomes a
passage, which is the safer failure (content kept, heading lost) than the reverse.

## Why lexical passage choice

The reference's real path is a cross-encoder reranker; its keyless fallback takes each page's first
paragraph. This build has no reranker, so it chooses the block with the most distinct query-token
hits, falling back to the first substantive block. That is deterministic, needs no model, and is
better than a table of contents. The divergence is recorded in `docs/spec/search-read.md` and in
the config's known-imperfect list.

`evidence[].score` is the result's relevance score for the same reason: a passage score without a
reranker would be invented precision.

## Failure mapping

`ErrorCode` → `FetchFailedReason`:

| code | reason |
|---|---|
| `StageTimeout` / `Timeout` / `TotalTimeout` | same name |
| `BlockedByChallenge` | `blocked_by_challenge` |
| `HttpStatus` / `NotModified` | `http_status` |
| everything else, including `BrowserUnavailable` | `error` |

A missing browser is a machine failure; the page was not read. Marking it `error` is honest about
the read without claiming the page is broken, and the reading pass never writes the cache, so a
machine failure cannot settle a row.

## Budgets

`max_tokens_out` bounds page text, not the envelope, matching `cache`'s existing semantics. The
reference subtracts a JSON-skeleton estimate before spending the evidence budget; this build does
not, because the skeleton is bounded by `max_results` and the estimate would be a second tokenizer
pass over the payload. The rule is stated in `docs/spec/tokens.md`; a caller who needs a hard total
budget should lower `max_results`.

`extract`'s budget is shape-aware because a metadata object cannot be "emptied past the budget"
without losing the answer. Dropping trailing rows/matches/JSON-LD blocks keeps the shape valid and
the cut visible.

## Deliberate divergences

| # | divergence | reason |
|---|---|---|
| D-12.1 | passage choice is lexical, not the reference's first-paragraph fallback | no reranker in this build |
| D-12.2 | `citation_id` is SHA-256/12, not SHA-1/12 | one digest already in the tree; the id is opaque |
| D-12.3 | `fetch_failed` is a closed enum, not free text | callers branch on it; the three non-timeout classes are source-derived |
| D-12.4 | `max_tokens_out` bounds page text, not the whole JSON document | same rule as `cache`; the envelope is bounded by `max_results` |
| D-12.5 | `deep` reads 3 pages by default, not "every candidate" | a 20-fetch default is a crawl, and `max_fetches` is the lever |
