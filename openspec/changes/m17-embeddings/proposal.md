# Proposal — m17: the opt-in semantic layer

## Why

`find-similar` declares its vector leg absent, `cache mode=hybrid` falls through to full-text, and
`evidence_score.components.context_cosine` is always `0.0`. Those are honest absences, but they are
absences: a caller who already runs an embedding model has no way to use it, and every "semantic"
question is answered lexically.

Two constraints shape the answer:

- **No bundled model, no native extension.** An ONNX runtime is a second binary; `sqlite-vec` is a
  per-platform `.so`. The keyless install must stay one offline binary.
- **Absence must stay visible.** With no service configured nothing changes, and every payload still
  says which legs answered.

## What Changes

- `FERRET_EMBED_API_BASE` (+ key, model, width) points at an OpenAI-compatible
  `POST <base>/embeddings`, with a strict answer check and a redacted key.
- A local `ferret_page_vectors` table (plain SQLite, `f32` blobs) and a brute-force cosine scan.
- `ferret embed` backfills cached pages; `--force` re-embeds current ones; one page's failure does
  not stop the run.
- `find-similar` gains a vector leg and reports `embedding_available: true` only when a service is
  configured and the table has vectors.
- `cache mode=hybrid` fuses full-text and vectors by reciprocal rank.
- `FERRET_CONTEXT_RANK=1` re-scores search results by semantic closeness, filling `context_cosine`.
- `status` and `doctor` report `remote`/`ok` for a configured service instead of a hard `missing`.

## What is NOT covered

- **A bundled model.** No ONNX runtime, no download, no startup warmup.
- **A native vector index.** Brute force, deliberately; the scale where that stops working is
  recorded.
- **Per-request model selection.** One embedding space per install.
- **Embedding answer sets.** Only page bodies are embedded.
- **An MCP `embed` tool.** The surface stays at eight tools; backfill is a CLI maintenance action.
- **The reference's agent-context rank.** `context_cosine` measures query↔result closeness here.

## Accountability

- **Snapshot regression**: unchanged. No new required wire field; `embedding_available` already
  existed and `context_cosine` already existed as a required component.
- **Unit tests**: client contract, table invariants, backfill, hybrid fusion, context rank.
- **Config tests**: defaults, env overrides, invalid base/width.
