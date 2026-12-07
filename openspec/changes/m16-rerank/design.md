# Design — opt-in reranking

## Where it sits

`assemble` already owns the fused list, the filters and the telemetry. Reranking goes between fusion
and filters, which is the only place that satisfies both rules: telemetry must describe what the
caller receives, and a threshold drop must not leave an engine's `dedup_kept` counting a result
nobody will see.

That makes `assemble` asynchronous. It is called once per search and already lives in an async path,
so the change is a signature and an `.await`, not a new stage.

## Why a malformed answer is an error

A reranker returns an ordering. An ordering with a duplicate index, an out-of-range index or a
non-finite score is not a partial ordering that can be merged — it is a broken service. Falling back
to fusion order (with a `warning`) is strictly better than trusting half of it.

The reference treats these cases the same way and enforces the same "no fewer than requested" rule.

## The score decomposition stays honest

`evidence_score.final` is the fusion composite explained by `components`. Overwriting it with the
model's score would make the decomposition a lie. So:

- `relevance_score` = the model's score (clamped);
- `components.cross_encoder` = the same;
- `final` = unchanged fusion composite;
- `explanation` gains `rerank=…`.

The captured reference payloads already show `relevance_score` and `final` disagreeing, so a caller
that compares them is comparing two different questions — exactly as before.

## Configuration, not a parameter

A per-request switch would make two answers to the same query incomparable and invite a caller to
toggle it to chase a number. The install either has a reranker or it does not.

## Key handling

The key is a credential. It goes in an `Authorization` header, never in the URL, and the client's
`Debug` prints `<redacted>`. Error strings from the transport are the transport's own; they do not
include the header.

## Divergence

The reference bundles an ONNX reranker by default and downloads it. This build has no local model:
reranking exists only when the caller points at a service. That keeps the single-binary, no-download
installation honest, and it is recorded in the config ledger.
