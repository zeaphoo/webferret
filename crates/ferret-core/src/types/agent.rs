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
    /// the reference's `number`, typed `integer` by seven keyless captures — every one of them scored the fallback's `relevance_score` of `1.0`, and `JSON.stringify(1.0)` is `1`. See EXACT_TYPES: the field is a float, which is what a reranked reference emits
    pub score: f64,
    /// present in 100% of parent instances and nullable — required key, value may be null
    pub section_heading: Option<String>,
    pub source_span: SourceSpan,
    pub title: String,
    pub url: String,
}

/// `sources[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AgentSource {
    /// present in 36% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetch_error: Option<String>,
    pub fetched: bool,
    pub markdown_content: String,
    pub title: String,
    pub url: String,
}

/// `steps[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AgentStep {
    pub action: AgentStepAction,
    pub detail: String,
    pub time_ms: u64,
}

/// `(root)`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AgentOutput {
    /// present in 29% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// present in 43% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Vec<EvidenceItem>>,
    pub pages_fetched: i64,
    /// present in 71% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_time_ms: Option<u64>,
    pub result: String,
    pub sampling_supported: bool,
    pub sources: Vec<AgentSource>,
    pub steps: Vec<AgentStep>,
    pub total_time_ms: u64,
    /// OPTIONAL-BY-SOURCE: a partial failure the caller can act on — every fetch failing, or a requested `schema` that could not be honoured. Absent when the run went as asked
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}
