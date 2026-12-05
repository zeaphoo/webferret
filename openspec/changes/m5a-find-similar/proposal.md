# `find-similar`: two legs, fused, and honest about the third

## Why

`find-similar` is the reference's hybrid retriever: full-text over the cache, embeddings over the
same pages, and a web search, fused by reciprocal rank. This port has two of the three legs and
no embedding model — which is exactly the state the reference reports for itself when its index is
empty: `embedding_available: false` plus a `cold_start` advisory. So the tool can be honest
rather than absent.

## What changes

- **Six captures** (`parity/fixtures/similars.json`) over concept queries, a URL seed, a
  cache-only call, a web-only call, a domain filter and a query with no matches.
- **`find-similar` joins the contract pipeline** as the sixth tool: the shape check covers 96
  captures.
- **Key terms** ported from the reference's `key-terms.ts`: title words first, then headings,
  then bold text, then the opening paragraph, stopword-filtered and capped at 20.
- **Fusion** by reciprocal rank with `k = 60`, carrying the raw fused score as
  `relevance_score` — a top hit is `1/61`, not `1.0`.
- **The `cold_start` advisory**, naming the two causes this build can detect and the knob that
  would tune it.
- **`ferret find-similar`** and an MCP tool.

## What is explicitly NOT covered

- **The embedding leg.** No model ships, so `embedding_available` is always false and `method` is
  never `embedding`. The reference behaves the same way with no sentence-transformers installed.
- **`evidence[]` per result**, which needs the evidence builder. The capture has it at 83%
  presence; this port returns results without it and says so here.
- **`mode: crawl-rank`**, 384 lines of seed-page link ranking.
- **`threshold`, `ranking_debug`, `include_full_markdown` and the token budgets.**
- **The cold-start cache seeding**: the reference runs a search first when a domain has fewer
  than five cached pages.

## Parity layer this change is accountable for

**Shape parity**, over a contract this change brings to 96 captures. Ranking parity is not
claimed and could not be: the reference's captures were produced against its own baseline cache
(51 pages), this port's against whatever it has fetched — comparing result sets would compare two
corpora. What is comparable is the shape, the leg bookkeeping, and the score arithmetic, and
those are tested.
