//! Generated skeleton — see `cargo run -p xtask --bin gen-types`.
//!
//! Hand-corrected after generation: numeric domains, source-derived
//! types for paths the capture never populated, and doc comments.
//! Regenerating overwrites this file; do not hand-edit without
//! re-running the generator first.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[allow(unused_imports)]
use super::handwritten::*;
#[allow(unused_imports)]
use crate::enums::*;
#[allow(unused_imports)]
use crate::tristate::TriState;

/// `evidence[].source_span`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SourceSpan {
    pub end: u64,
    pub start: u64,
}

/// `evidence[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EvidenceItem {
    pub citation_id: String,
    pub excerpt: String,
    pub score: f64,
    /// present in 100% of parent instances and nullable — required key, value may be null
    pub section_heading: Option<String>,
    pub source_span: SourceSpan,
    pub title: String,
    pub url: String,
}

/// `results[].match_signals`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MatchSignals {
    /// REQUIRED-BY-CAPTURE, OPTIONAL-BY-SOURCE (see FORCE_OPTIONAL): every captured run carried it only because none produced `ok`. Absent is valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fts5_rank: Option<i64>,
    pub fused_score: f64,
}

/// `results[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SimilarResult {
    pub markdown: String,
    pub match_signals: MatchSignals,
    pub relevance_score: f64,
    pub source: String,
    pub title: String,
    pub url: String,
}

/// `(root)`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FindSimilarOutput {
    pub cache_hits: i64,
    /// present in 17% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_seeded: Option<bool>,
    pub cold_start: String,
    pub embedding_available: bool,
    /// present in 83% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Vec<EvidenceItem>>,
    pub method: String,
    pub response_time_ms: u64,
    pub results: Vec<SimilarResult>,
    pub search_hits: i64,
    pub total_time_ms: u64,
}
