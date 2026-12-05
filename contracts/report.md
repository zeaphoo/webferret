# Baseline capture report

Generated: 2026-12-05T14:50:31.424Z
Reference: wigolo 0.3.5 (`/home/ubuntu/.npm/_npx/6301df25ace19226/node_modules/wigolo/dist/index.js`)

> ⚠️ **Degraded capture.** 17/41 (41%) search runs returned zero results.
> This machine egresses from a datacenter IP, so DuckDuckGo serves a captcha (HTTP 202)
> and several engines trip their breakers. The failure envelopes captured here are
> real and worth matching, but the *healthy* SERP shape is under-represented.
> See README.md — the three parity layers — for what this does and does not block.

## Capture health

| tool | runs | parsed | timed out | median ms | p90 ms |
|---|---|---|---|---|---|
| search | 41 | 41 | 0 | 11485 | 16368 |
| fetch | 30 | 30 | 0 | 5250 | 17600 |
| extract | 8 | 8 | 0 | 1355 | 2286 |
| crawl | 5 | 5 | 0 | 2752 | 4033 |
| diff | 6 | 6 | 0 | 1199 | 2175 |
| find-similar | 6 | 6 | 0 | 1854 | 8401 |
| cache | 10 | 10 | 0 | 1131 | 1139 |
| watch | 13 | 13 | 0 | 1172 | 1981 |
| research | 7 | 7 | 0 | 20480 | 39478 |
| agent | 7 | 7 | 0 | 18978 | 25747 |

## search: observed envelopes

| field | values | count |
|---|---|---|
| status | `partial` | 24 |
| status | `failed` | 17 |
| reason | `some_engines_failed` | 26 |
| reason | `off_query` | 12 |
| reason | `all_engines_failed` | 3 |

## search: result-set shape

| results count | runs |
|---|---|
| 0 | 17 |
| 10 | 14 |
| 1 | 4 |
| 8 | 4 |
| 6 | 1 |
| 11 | 1 |

## search: engine reliability

| engine | ok | error | skipped | contributed | top error |
|---|---|---|---|---|---|
| duckduckgo | 0 | 36 | 0 | 0 | `soft-deadline timeout: engine did not respond wit…` ×21 |
| bing | 7 | 20 | 0 | 72 | `off_query: 10 results share too little with the q…` ×15 |
| wikipedia | 20 | 4 | 0 | 32 | `soft-deadline timeout: engine did not respond wit…` ×3 |
| devdocs | 8 | 0 | 0 | 2 |  |
| mdn | 8 | 0 | 0 | 47 |  |
| stackoverflow | 5 | 0 | 0 | 26 |  |
| crates-io | 4 | 1 | 0 | 5 | `off_query: 10 results share too little with the q…` ×1 |
| hn-algolia | 4 | 0 | 0 | 21 |  |
| lobsters | 0 | 4 | 0 | 0 | `soft-deadline timeout: engine did not respond wit…` ×4 |
| bing_news | 2 | 2 | 0 | 13 | `off_query: 10 results share too little with the q…` ×2 |
| arxiv | 3 | 0 | 0 | 4 |  |
| semantic-scholar | 0 | 3 | 0 | 0 | `Semantic Scholar returned 429` ×3 |
| openalex | 3 | 0 | 0 | 26 |  |
| dblp | 0 | 3 | 0 | 0 | `Unexpected token '<', "<!doctype "... is not vali…` ×3 |
| openreview | 0 | 3 | 0 | 0 | `OpenReview returned 400` ×3 |
| ddg-image | 0 | 2 | 0 | 0 | `soft-deadline timeout: engine did not respond wit…` ×2 |

## fetch: tier distribution

| fetch_method | runs |
|---|---|
| `http` | 20 |
| `(absent)` | 6 |
| `browser` | 4 |

## fetch: failures

| error | runs |
|---|---|
| `The site's bot protection served a challenge page that could not be cleared aut…` | 2 |
| `Upstream returned HTTP 404` | 1 |
| `Upstream returned HTTP 419: Sorry` | 1 |
| `Connection reset (ECONNRESET)` | 1 |
| `HTTP 429 from https://en.wikipedia.org/wiki/Reciprocal_rank_fusion` | 1 |

## Latency distribution (all runs)

- min 1124ms
- p50 2752ms
- p90 17411ms
- max 107428ms

## Findings

### 1. Three surfaces, one payload — `warning` becomes `notice` over MCP

The CLI prints the tool result verbatim, so a degraded search carries a
`warning` field. The MCP server does not: `buildSearchContentBlocks` strips
`warning` and re-emits it as `notice`, merging with any existing `notice`.
`format=stream_answer` reshapes the whole envelope again into `{ stream, ...rest }`.

A caller that switches from CLI to MCP sees the same data under a different
key. The port implements all three projections explicitly rather than treating
"the JSON" as one thing.

### 2. A failure has two shapes, chosen by surface

Over the CLI, `fetch` returns its normal payload with prose in `error` and no
`stage`. Over MCP it returns `{ error, error_reason, stage }` where `error` is a
machine code. Both are contract. See specs/core/response-contract.

### 3. `evidence_score.components.cross_encoder` is tier-dependent

0 of 24 fast-tier runs contain it; every result in a full-tier run does. It is
`Option<f64>`, present exactly when the reranker ran.

### 4. `results` is always present and sometimes empty

It appears in 59% of runs by run-count, because 41% of runs had no results. The
key itself is always there. A run-based presence model would have typed it
`Option<Vec<_>>` and broken every successful search. This is why the contract
uses an instance denominator.

### 5. The same path name means different things per tool

`images[]` is `Vec<String>` of asset URLs in fetch and an array of objects in
search. `links[]` is `Vec<String>` in fetch. A merged type set would have
produced one wrong type for both, which is why the contract and the generated
types are per-tool.

### 6. `reason` looks required but is not

Every captured response had a `reason` because no run produced `status: ok`. The
reference emits `reason` only alongside `partial` / `empty` / `failed`. This is
a coverage gap the source resolves; recorded as source-derived.

### 7. `--force-refresh` on a cold cache degrades fast-tier latency 5×

Fast-tier queries returned in ~2s initially, then ~11.5s consistently — engine
pacing or breaker rest, not noise. Reproduce before deciding whether to copy it.

### 8. Reference bug: page bodies are never cached on `search`

`cacheContent failed: Database not initialized.` The content-fetch stage
outlives database shutdown in the one-shot CLI path. Not ported; see
`openspec/specs/core/parity/divergences.md` D-1.

### 9. The browser tier is revision-pinned

`playwright-core` in the reference pins chromium 1223. With only a newer host
browser the tier is silently unavailable and full-tier searches hang past 120s
auto-installing it mid-call. See D-2.

### 10. DuckDuckGo is effectively dead from this host

0 successful calls in 36 attempts. Bing carries the pool. Engine health and
pacing are load-bearing, not decorative.
