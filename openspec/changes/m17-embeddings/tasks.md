# Tasks — the opt-in semantic layer

## 1. Vector arithmetic and storage

- [x] 1.1 `ferret_core::vector`: cosine, `f32` blob round-trip, no-signal rules.
      — `cargo test -p ferret-core --lib vector`.
- [x] 1.2 `ferret_store::vectors`: table, put/get, width and hash checks, candidates.
      — `cargo test -p ferret-store --lib vectors`.

## 2. The service

- [x] 2.1 Config: base/key/model/width, `context_rank`, validation.
- [x] 2.2 `ferret-embed`: OpenAI-compatible client, batching, strict answer, redacted key.
- [x] 2.3 `backfill`: candidates, per-page failure, report.
      — `cargo test -p ferret-embed`.

## 3. Consumers

- [x] 3.1 `ferret embed` CLI command.
- [x] 3.2 `find-similar` vector leg, `embedding_available`, method vocabulary.
- [x] 3.3 `cache mode=hybrid` fusion.
- [x] 3.4 `context_cosine` pass in the orchestrator.
- [x] 3.5 `status`/`doctor` report a configured service honestly.

## 4. Docs

- [x] 4.1 `docs/spec/embeddings.md`, and updates to find-similar/cache-tool/status/doctor/protocol.
- [x] 4.2 Config ledger entry and the known-imperfect notes.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean.
