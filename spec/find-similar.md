# `find-similar`: pages that resemble a page or a concept

Given either a page or a concept, return pages that belong with it. Two retrievers answer — a
full-text index over the local store, and an ordinary web search — and their ranked lists are fused
into one. A caller can switch either leg off.

The third retriever the concept implies, an embedding index, is **absent here and reported as
absent**: `embedding_available: false` plus a `cold_start` advisory. That is not a stub. An
implementation without a semantic index has to say so, because the scores it returns are keyword
evidence and a caller who reads them as semantic similarity will over-trust them.

## Request

| field | meaning |
|---|---|
| `url` | a page to find neighbours of. Its own text becomes the query, and it is excluded from the answer |
| `concept` | a phrase to find pages about. Mutually usable with `url`; `concept` wins when both are given |
| `limit` | maximum results, applied after fusion and after domain filtering |
| `include_cache`, `include_web` | switch a leg off |
| `include_domains`, `exclude_domains` | host filters, applied to the fused list |

A request with neither a usable concept nor a cached seed produces an **empty result set with the
cold-start advisory**, not an error. Asking a cache-less install to find similar pages is a
legitimate question with a null answer.

## Query terms

- A concept becomes key terms by the same rules as the key-term extractor: title words first, then
  headings, then bold text, then the opening paragraph, capped, stopword-filtered.
- A `url` seed whose page is cached becomes key terms from that page's title and body. A seed that
  is **not** cached contributes no terms, and the cache leg is then skipped rather than run empty.
- A web leg asked for a `url` seed uses the seed page's **title** as its query, not its body: the
  title is what a search engine can match.

## Fusion

Reciprocal rank, `k = 60`:

```
contribution(rank) = 1 / (60 + rank + 1)          rank is 0-based within a leg
score(url)        = sum of contributions over the legs that returned it
```

Three consequences that are deliberate and are pinned by tests:

1. **`relevance_score` is the raw fused score.** A page ranked first in one leg scores
   `1/61 ≈ 0.0164`. It is *not* normalised to 1.0. Normalising would present the best of a weak set
   as a strong match, which is the opposite of what a caller asking for similar pages needs to know.
2. **A page both legs return scores about twice a page one leg returns**, which is the reason to run
   both.
3. The legs are processed cache first, web second, and the sort is **stable**, so a tie keeps the
   cache result ahead. `source` names the first leg that returned the page: `cache` or `search`.
   `fts5_rank` is set for cache-leg hits only, and is 1-based.

A page is similar to itself only in a degenerate sense, so the seed page is dropped from both legs
before fusion.

## Domain filters

A host matches a filter entry when it is the entry or ends with `.` + the entry. Include filters
are applied first and must match at least one entry; exclude filters then win over include. A page
whose URL has no host matches nothing and survives only when no include list was given.

## Method

`method` names the strongest leg that answered:

| cache hits | search hits | `method` |
|---|---|---|
| >0 | >0 | `hybrid` |
| 0 | >0 | `search` |
| >0 | 0 | `fts5` |
| 0 | 0 | `fts5` |

`fts5` is the honest name for a keyword answer even when both legs were empty: this build's cache
leg *is* full-text, and there is no embedding leg that a more flattering name could refer to.

## The cold-start advisory

A single string, assembled from the notices that apply, in this order, separated by one space:

1. **Always**: the embedding index is unavailable, ranking falls back to keyword matching.
2. **Thin local evidence**: when the cache leg returned between 1 and 2 hits, say how many, how
   many pages the cache holds overall, and that the signal is thin — then name what would
   corroborate it (the web leg, or crawling the sources).
3. **Weak top match**: when the best fused score is below 0.02, say so and repeat that the score is
   the raw signal rather than a normalised one, because a caller who sees 0.016 needs to know
   whether that is bad or merely unscaled.

The count in notice 2 is the number of **cache hits**, not the number of returned results: results
are limited and filtered after fusion, so a `limit=2` request over five cache hits must not report
"Only 2 cache matches".

## `cache_seeded`

Present and `true` when the request's seed page was found in the cache; absent otherwise. It reports
that the answer rests on a page this install already had.

## Not covered

- **Embeddings.** No index, no model, no download inside a request. The advisory exists to make
  that a stated limitation rather than a silent quality difference.
- **Markdown in results.** `markdown` is always empty: a caller asking for similar pages wants the
  neighbours, and shipping five page bodies is a different request. The reference strips it unless
  asked, so an empty field is the same shape.
- **Ranking quality against the reference.** The fused numbers are pinned; which pages each web leg
  returns is not, because that is a live search.

## Acceptance

| capture | pins |
|---|---|
| `f01` cache-only concept, `limit=3` | three results, all `source: cache`, `fts5_rank` 1..3, `relevance_score` 1/61, 1/62, 1/63, `method: fts5` |
| `f02` same with the web leg on | the web leg added nothing to the top three, so the same three results and the same scores |
| `f03` URL seed already cached | the seed is excluded from its own neighbours, and `cache_seeded: true` |
| `f04` web-only concept over an empty cache | no results at all, `0`/`0` hits, advisory with only its first notice, no error |
| `f05` include-domain filter | two results, both `postgresql.org`, thin-cache advisory |
| `f06` a concept nothing matches | still returns the two cache rows the full-text leg found, and says the signal is thin |
