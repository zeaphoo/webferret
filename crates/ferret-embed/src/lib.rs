//! Embeddings: an opt-in service, and the local table it fills.
//!
//! There is no bundled model. `sqlite-vec` is a per-platform native extension and an ONNX runtime is
//! a second binary's worth of dependency, so this crate talks to an **OpenAI-compatible**
//! `POST <base>/embeddings` that the caller runs — the same decision the reranker makes, for the same
//! reason: the keyless install must work without a model.
//!
//! Two pieces:
//!
//! - [`EmbeddingClient`] — the HTTP contract: batching, a strict answer check, a redacted key.
//! - [`backfill`] — walk the cache, embed what has no current vector, write it.
//!
//! `docs/spec/embeddings.md` is the written form.

mod backfill;
mod client;

pub use backfill::{BackfillReport, backfill};
pub use client::EmbeddingClient;

/// The text bound sent to the service. Many servers reject an over-length input rather than
/// truncating it, and a 400 KB page would fail a cache write that has nothing wrong with it.
///
/// The same bound the reference applies (`embeddingMaxTextLength`), kept as a constant because it is
/// a transport fact rather than a preference.
pub const MAX_TEXT_CHARS: usize = 8_000;
