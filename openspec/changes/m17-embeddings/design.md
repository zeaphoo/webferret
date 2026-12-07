# Design — the opt-in semantic layer

## Why a plain table

`sqlite-vec`'s `vec0` is a loadable native extension, and this build never loads one — the migration
registry already skips `001-sqlite-vec` for that reason. Shipping it would mean a `.so`/`.dylib` per
platform inside a project whose whole premise is one offline binary.

So the table is `ferret_page_vectors`, created outside `ferret-core/migrations/` (which is
digest-checked against the reference), and the query is a scan in Rust. At thousands of rows that is
microseconds; the decision is recorded with the scale at which it would need revisiting.

## Why the model id includes the endpoint

Two services can serve the same model name with different weights. A vector from one is not
comparable with a vector from the other, and averaging or ordering them would be arithmetic over
unrelated spaces. The stored `model` is `model @ endpoint`, and every reader filters on it. The cost
is that moving the service invalidates the table; the next `ferret embed` refills it.

## Why the width is fixed per install

A cosine between vectors of different widths is not a partial comparison — it is a number about
nothing. `FERRET_EMBED_DIMENSIONS` is validated at startup, the client rejects an answer whose width
differs, `put_vector` refuses a mismatch, and `vectors()` skips a row whose blob disagrees with its
recorded width. Four checks, because each one alone leaves a path where a wrong-width vector reaches
a comparison.

## Why content_hash is stored

A vector describes the text it was computed from. If the page changes, the vector is stale, and
using it would answer a question about text that is no longer there. `current_vector` returns a
vector only when the hash matches; `pages_for_embedding` treats a changed page as a candidate again.

## Order of operations in search

```
dispatch → fuse → context rank (opt-in) → rerank (opt-in) → threshold → filters → telemetry
```

Context rank is a weak, query-level signal and runs first; the reranker is a stronger one and
overwrites `relevance_score`. `context_cosine` survives the rerank as the record of what the semantic
pass saw, and `evidence_score.final` is rescaled by context rank but not by the reranker (it remains
the composite the decomposition explains).

## Why `mode=hybrid` does not apply the query to the vector leg

The filter's query is the text the vector leg compares against. Applying it as a full-text
restriction would require every vector hit to also match the words, which is exactly the keyword
behaviour the vector leg exists to escape. `url_pattern` and `since` still apply: they say which
pages the caller is willing to see.

## Fallbacks

Every failure is a degraded leg, not a failed tool: a failed embed leaves the other legs, a failed
context rank keeps the scores, and an empty table falls through to full-text. Each sets a warning or
a `cold_start` notice, because a caller cannot see the difference between "no semantic leg" and "a
semantic leg that agreed with the keywords".
