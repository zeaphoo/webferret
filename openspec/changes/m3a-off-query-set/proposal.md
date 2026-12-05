# The off-query guard judges a set, not a result

## Why

The port drops search results one at a time: a result whose title and snippet share less
than 0.15 with the query is discarded. The reference drops a whole engine's answer only
when the *set* is incoherent — under 20% of its results touch the query, and none of the
top three do.

That difference is not a matter of taste, it is a behavioural gap with a measurement:

```
error[E0499] cannot borrow as mutable
  reference: bing returned 10 results, 2 survived to the output   → partial
  port:      bing returned 10 results, 0 survived                 → failed/off_query
```

Ten real Stack Overflow pages about a Rust borrow error were thrown away because no
single one of them repeated the literal query text. The reference's guard, which asks
whether the answer *as a whole* is about the query, keeps them.

So the port is not merely stricter — it is wrong in the direction that turns a good answer
into "the engines had nothing", which is the one failure mode a search tool must not
invent.

## What changes

- **`is_off_query_set` replaces the per-result filter**: the reference's whole algorithm,
  ported — minimum set size, the 20% relevance share, the top-three exemption, per-script
  token filtering, and the token matching that makes it usable on real text (stopwords in
  six languages, unspaced-script bigrams, numeronyms like `k8s`, one-slip typo tolerance,
  hyphen joining, and the URL as matching text).
- **The engine outcome stays the reference's**: an engine whose set is dropped becomes
  `error` with `off_query: N results share too little with the query`, and the pool
  reason becomes `off_query` — which the port already did, and which is why the earlier
  "labelling defect" reading of `m02` was wrong.
- **`is_decoy` keeps its own, different question**: "did this engine answer with nothing
  that is about the query", asked before the set is judged, because a decoy is a
  re-request and a thin set is not.

## What is explicitly NOT covered

- **Reranking, the score floor, and the cross-encoder.** The reference's
  `DEFAULT_SEARCH_SCORE_FLOOR = 0.05` slices the tail of an already-ranked set; it needs
  the rerank fold, which needs page text. Different change.
- **`brand-collision`, `domain-quality` and `score-floor`'s per-engine rescue.** All of
  them operate on evidence scores this tier does not compute yet.
- **The reference's `hint` that names the vertical** when a query is misrouted. Not
  observable on the wire.

## Parity layer this change is accountable for

**Degradation parity**, and specifically the `failed` versus `partial` boundary, which is
the label a caller branches on. Shape parity must not regress: the guard only removes
results, it never changes a result's fields.

Ranking parity is not claimed. The guard decides which results survive, so it does move
the *set*, but this egress cannot judge whether the surviving order is better.
