# Proposal — m16: opt-in reranking

## Why

Fusion ranks by reciprocal rank, domain quality and lexical overlap. Those are honest signals but
they cannot read a page's meaning, and a caller who already runs a reranking model — locally or as a
service — has no way to use it. The reference accepts a remote reranker
(`WIGOLO_RERANKER=remote`); this build ignores the question entirely.

The default must stay keyless and model-free: the install with no endpoint configured behaves
exactly as it does today.

## What Changes

- `FERRET_RERANK_API_BASE` (+ key, model) points `search` at a Cohere-style `POST <base>/rerank`.
- Fused results are rescored; `relevance_score` and
  `evidence_score.components.cross_encoder` carry the model's score, and the explanation names it.
- `FERRET_RELEVANCE_THRESHOLD` drops results below a score before filters and telemetry.
- A malformed service answer is an error and keeps the fusion order, with a `warning` saying so.
- Configuration validation: an `http(s)` base, a finite non-negative threshold.

## What is NOT covered

- **Embeddings / a vector index.** `find_similar` still reports `embedding_available: false`.
- **A bundled ONNX model.** No runtime download; the service is the caller's.
- **Reranking a cache replay.** A stored answer keeps its stored order.
- **A per-request toggle.** Reranking is a property of the install.

## Accountability

- **Snapshot regression**: unchanged; `cross_encoder` was already an optional component and stays
  absent with no endpoint.
- **Unit tests**: client contract (ordering, malformed answers, non-2xx, key redaction) and
  orchestrator behaviour (reorder, threshold, fallback).
- **Config tests**: defaults, env overrides, invalid base/threshold.
