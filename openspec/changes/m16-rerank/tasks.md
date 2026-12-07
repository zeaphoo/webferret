# Tasks — opt-in reranking

## 1. Transport and config

- [x] 1.1 `ferret-http::post_json` (JSON POST through the same byte-capped client).
- [x] 1.2 Config: base/key/model/threshold, defaults, env, validation.
      — `cargo test -p ferret-config --lib rerank`.
- [x] 1.3 `ferret-search::rerank`: request, strict answer validation, ordering, key redaction.
      — `cargo test -p ferret-search --lib rerank`.

## 2. Orchestration

- [x] 2.1 `SearchService` builds the client from config; `assemble` is async.
- [x] 2.2 Rerank after fusion, before filters/telemetry; threshold applied there.
- [x] 2.3 `relevance_score`, `cross_encoder`, explanation updated; `final` untouched.
- [x] 2.4 A failure keeps fusion order and sets `warning`.
      — `cargo test -p ferret-search --lib orchestrator::tests`.

## 3. Docs

- [x] 3.1 `docs/spec/rerank.md`, README/protocol notes, spec-delta.
- [x] 3.2 Config ledger entry and the "no local model" known-imperfect note.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean.
