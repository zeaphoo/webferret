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

/// `brief.highlights[].source_span`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SourceSpan {
    pub end: u64,
    pub start: u64,
}

/// `brief.highlights[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BriefHighlight {
    pub relevance_score: f64,
    /// present in 100% of parent instances and nullable — required key, value may be null
    pub section_heading: Option<String>,
    pub source_index: i64,
    pub source_span: SourceSpan,
    pub source_title: String,
    pub source_url: String,
    pub text: String,
}

/// `brief.sections.comparison`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BriefComparison {
    pub comparison_points: Vec<serde_json::Value>,
    pub entities: Vec<String>,
    pub tradeoffs: Vec<serde_json::Value>,
}

/// `brief.sections.overview.cross_references[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CrossReference {
    pub confidence: ResearchConfidence,
    pub finding: String,
    pub source_indices: Vec<i64>,
}

/// `brief.sections.overview`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BriefOverview {
    pub cross_references: Vec<CrossReference>,
    pub key_findings: Vec<String>,
}

/// `brief.sections`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BriefSections {
    /// REQUIRED-BY-CAPTURE, OPTIONAL-BY-SOURCE (see FORCE_OPTIONAL): every captured run carried it only because none produced `ok`. Absent is valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<BriefComparison>,
    pub gaps: Vec<ResearchGap>,
    pub overview: BriefOverview,
}

/// `brief`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ResearchBrief {
    pub highlights: Vec<BriefHighlight>,
    pub key_finding_sources: Vec<i64>,
    pub key_findings: Vec<String>,
    pub per_source_char_cap: i64,
    pub query_type: ResearchQueryType,
    pub sections: BriefSections,
    pub topics: Vec<String>,
    pub total_sources_char_cap: i64,
}

/// `citations[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ResearchCitation {
    pub index: u32,
    pub snippet: String,
    pub title: String,
    pub url: String,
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

/// `rejected_sources[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RejectedSource {
    pub reason: SourceRejectReason,
    pub stage: SourceRejectStage,
    pub url: String,
}

/// `sources[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ResearchSource {
    /// present in 18% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "TriState::is_absent")]
    pub content_completeness: TriState<crate::types::fetch::ContentCompleteness>,
    /// present in 64% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetch_error: Option<String>,
    pub fetched: bool,
    pub markdown_content: String,
    pub relevance_score: f64,
    pub title: String,
    pub url: String,
}

/// `(root)`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ResearchOutput {
    /// REQUIRED-BY-CAPTURE, OPTIONAL-BY-SOURCE (see FORCE_OPTIONAL): every captured run carried it only because none produced `ok`. Absent is valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<ResearchBrief>,
    pub citations: Vec<ResearchCitation>,
    pub depth: String,
    /// present in 29% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// present in 71% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Vec<EvidenceItem>>,
    /// REQUIRED-BY-CAPTURE, OPTIONAL-BY-SOURCE (see FORCE_OPTIONAL): every captured run carried it only because none produced `ok`. Absent is valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejected_sources: Option<Vec<RejectedSource>>,
    pub report: String,
    /// present in 71% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_time_ms: Option<u64>,
    pub sampling_supported: bool,
    pub sources: Vec<ResearchSource>,
    pub sub_queries: Vec<String>,
    pub total_time_ms: u64,
}
