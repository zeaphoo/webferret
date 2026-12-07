# Reranking: an opt-in second opinion

Fusion produces an order. When a caller configures a reranking service, that order is rescored by a
model and — optionally — trimmed. With no endpoint configured, nothing here runs: the keyless install
must not depend on a model, and a response must not imply one.

## Configuration

| variable | meaning |
|---|---|
| `FERRET_RERANK_API_BASE` | base URL of a Cohere-style service; unset (or empty) disables reranking |
| `FERRET_RERANK_API_KEY` | optional bearer token |
| `FERRET_RERANK_MODEL` | model name sent with each request (default `bge-reranker-v2-m3`) |
| `FERRET_RELEVANCE_THRESHOLD` | drop results below this score; `0` (default) keeps all |

There is no per-request knob. Reranking is a property of the install, like the engine pool: a caller
that could switch it per call could not tell whether two answers are comparable.

The base must be an `http(s)` URL. A malformed base, a non-finite threshold or a negative threshold
is a configuration error at startup, naming the field.

## The request and the answer

`POST <base>/rerank`:

```json
{ "model": "bge-reranker-v2-m3",
  "query": "postgres logical replication",
  "documents": ["title\nsnippet", "…"],
  "top_n": 10 }
```

Each candidate is `title` and `snippet` joined by a newline. `top_n` is the number of candidates.

The answer must be `{"results":[{"index":0,"relevance_score":0.83}, …]}`; `score` is accepted as an
alias for `relevance_score`. Every rule below is an **error**, and an error is not a partial
ranking:

- `results` is missing or not an array;
- an index is missing, not an integer, out of range, or duplicated;
- a score is missing or not finite;
- fewer results than `top_n` (some servers score every document and return more, which is fine);
- the response is not 2xx, is not JSON, or the request times out.

A failure keeps the fusion order and sets `warning` to
`reranker unavailable; fusion order kept (<reason>)`. That is a degraded ordering, not a failed
search: the caller still gets results, and the sentence says what happened. The API key never
appears in a log line or a `Debug` print.

## What changes in the payload

For each scored result:

- `relevance_score` becomes the model's score, clamped to `[0,1]`;
- `evidence_score.components.cross_encoder` becomes that score;
- `evidence_score.explanation` gains ` rerank=<score>`.

`evidence_score.final` stays the fusion score: it is the composite the decomposition explains, and
overwriting it with a single model's opinion would make the decomposition a lie. The two numbers are
allowed to disagree, and in the captured reference payloads they already do.

Results below `FERRET_RELEVANCE_THRESHOLD` are dropped **before** filters and telemetry, so
`dedup_kept`, `engines_used` and `status` describe what the caller received.

## Order of operations

```
dispatch → fuse → rerank (or keep) → threshold → filters → telemetry/status → truncate
```

Reranking before the filters means a filtered-out result never costs a rerank slot's worth of
attention; reranking before telemetry means the counts stay honest.

## Not covered

- **Embeddings.** This rescoring is not a vector index, and `find_similar` still reports
  `embedding_available: false`.
- **A bundled model.** No ONNX runtime or model download; the service is the caller's.
- **A cached answer.** A replay serves the stored order and does not call the service; reranking a
  replay would make the same cached answer change between calls.

## Acceptance

| pin | means |
|---|---|
| no endpoint → no client, no request | the keyless default |
| scores are ordered best first | `rerank::tests::scores_are_ordered…` |
| out-of-range, duplicate, missing, non-finite and short answers are errors | `…malformed_answers…` |
| a non-2xx is an error | `…a_non_2xx…` |
| the key is never printed | `…debug_never_prints_the_key` |
| a configured reranker reorders and fills `cross_encoder` | `orchestrator::tests::a_reranker_reorders…` |
| the threshold drops low scores | `…the_threshold_drops…` |
| a failed service keeps fusion order and sets `warning` | `…a_failing_reranker…` |
