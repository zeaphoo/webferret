# Proposal — m12: search enrichment (depth tiers, filters, evidence, budgets)

## Why

`search` in this build answers one question well — "here are the ranked results" — and then stops.
The reference answers two more: "which of these pages actually says it" and "narrow the web before
you rank it". Both are local, deterministic, and need no model, which is why they are the next
change rather than a later one.

The gap has a measurable shape:

- `SearchOutput.evidence` and `SearchOutput.citations` are in the contract and have been `None` on
  every call since the type was generated. `crawl.rs` carries `evidence: None` with a comment
  naming the missing builder.
- The request surface has no domain, phrase or date narrows, and `search_depth` accepts one
  implemented tier while advertising four.
- `max_tokens_out` exists in `ferret-core` and is spent by `cache` only; `search`, `fetch`, `crawl`
  and `extract` ignore a caller's budget.

Reading pages is deliberately **not** part of `ferret-search`: the dependency-graph test says so.
This change adds the reading tier to `ferret-fetch` and the narrows to `ferret-search`, keeping the
fast tier unable to become slow.

## What Changes

- **`search_depth` has four tiers.** `ultra-fast` serves the answer cache only and returns a miss
  notice; `fast` dispatches and never reads; `balanced` is the default full ranking; `deep` reads
  the top result pages.
- **A page-reading pass.** `read: N`, `max_fetches`, `include_full_markdown` and `max_tokens_out`
  produce `evidence[]` with character-exact `source_span`s and `citations[]`, and mark failed pages
  in `fetch_failed` instead of substituting another result.
- **Filters.** `include_domains`, `exclude_domains`, `exact_match`, `from_date`, `to_date` and
  `time_range` narrow the fused set before telemetry and truncation. A narrowed search does not
  write the answer cache, and a cache replay applies the current call's narrows.
- **Budgets.** `max_tokens_out` now covers `search` page text, `fetch` markdown, `crawl` page bodies
  and `extract` data. Only `extract` reports the cut on the wire (`truncated`, `warnings`).
- **New closed values.** `fetch_failed` gains `blocked_by_challenge`, `http_status` and `error`
  (source-derived, because the reference's field is free text).
- **New optional fields.** `results[].markdown_content`, `extract.truncated`,
  `extract.warnings` — all absent unless triggered, so every captured payload round-trips unchanged.

## What is NOT covered

- **A reranker or embeddings.** No model is downloaded or called. Evidence uses a local lexical
  passage rule and says so.
- **An LLM answer.** `format: answer` / `stream_answer` do not synthesize prose.
- **Fetch interaction or authenticated reading.** No click/type/screenshot and no `use_auth`.
- **Sitemap/map crawl strategies, section extraction, PDF text.** Those belong to the crawl/extract
  change, not this one.
- **A rerun of the live capture.** No snapshot has a `read` call, so the reading shapes are
  source-derived and tested offline.

## Capabilities

### New Capabilities

- `search/depth`: the four tiers and what each promises about page reads and the cache.
- `search/reading`: the page-reading pass — plan, passages, evidence, citations, failure marking,
  budgets.
- `search/filters`: domain, phrase, date and time-window narrows, their order, and the cache rule.
- `fetch/budgets`: `max_tokens_out` across `fetch`, `crawl` and `extract`.

## Accountability

- **Snapshot regression**: must stay green unchanged. Every new field is optional and absent unless
  triggered; the closed-set extension adds serialization values, never changes an existing one.
- **Contract tests**: `crates/ferret-core/tests/{contract,snapshots}.rs` unchanged and green.
- **Unit tests**: `ferret-search` (filters, depth, cache bypass), `ferret-fetch` (`page_read`,
  `extract_tool::apply_budget`), `ferret-mcp` (parameter refusals and tier promises).

## Reference

The reference is the 0.3.5 `search` tool's `search_depth`, `read`, `max_fetches`, filter parameters
and `search-read`/`evidence` modules. Behaviour is taken from observable calls and the reference's
documented response contract; no source is translated. The two recorded divergences are the passage
choice without a reranker and the citation-id digest.
