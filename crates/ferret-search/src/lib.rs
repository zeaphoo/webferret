//! Fast-tier search for webferret.
//!
//! This crate answers one question — "what does the web say about this query" —
//! without reading a single page. It owns engine dispatch, weighted rank fusion,
//! per-engine health, and the vocabulary a caller needs to tell "the web had
//! nothing" from "our engines were blocked".
//!
//! # Why `fetch` is not a dependency
//!
//! Reading pages is a different tier with different failure modes and its own
//! budget. Keeping it out of this crate's graph means the fast tier *cannot*
//! accidentally become slow, which is a stronger guarantee than a comment saying
//! it should not.

pub mod client;
pub mod engine;
pub mod engines;
pub mod fanout;
pub mod filters;
pub mod fusion;
pub mod intent;
pub mod key_terms;
pub mod ledger;
pub mod off_query;
pub mod orchestrator;
pub mod patterns;
pub mod rerank;
pub mod score;
pub mod similar;
pub mod verticals;

pub use client::{ClientError, ClientResponse, EngineClient};
pub use engine::{
    Engine, EngineEntry, EngineFailure, EngineFuture, EngineOutcome, EngineQuery, EngineResult,
    FailureReason, PrepareFuture, Quality, RawResult, SkipReason, Transport,
};
pub use engines::{
    BING_SESSION_HEADERS, BING_WARMUP, BingEngine, DUCKDUCKGO_SESSION_HEADERS, DUCKDUCKGO_WARMUP,
    DuckDuckGoEngine, WikipediaEngine,
};
pub use fusion::{Fused, fuse};
pub use orchestrator::{SearchRequest, SearchService};
pub use rerank::{RerankClient, Scored};
