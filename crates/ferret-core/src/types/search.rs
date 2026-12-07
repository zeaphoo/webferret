//! Wire types for the `search` tool.
//!
//! Derived from the captured snapshots and maintained by hand. Numeric domains and
//! types for paths the capture never populated are chosen from the source contract;
//! comments above conditional fields record their observed presence.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[allow(unused_imports)]
use super::handwritten::*;
#[allow(unused_imports)]
use crate::enums::*;
#[allow(unused_imports)]
use crate::tristate::TriState;

/// `brand_collision_warning`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BrandCollisionWarning {
    pub brand_domains_in_top_3: Vec<serde_json::Value>,
    pub detected: bool,
    pub reason: String,
    pub suggested_rewrites: Vec<String>,
}

/// `citations[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Citation {
    /// present in 68% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citation_id: Option<String>,
    pub index: u32,
    pub snippet: String,
    pub title: String,
    pub url: String,
}

/// `engine_pool`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EnginePool {
    pub degraded: bool,
    pub healthy: u32,
    /// present in 90% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasons: Option<Vec<String>>,
    pub total: u32,
}

/// `engine_telemetry[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EngineTelemetry {
    pub dedup_kept: u32,
    /// present in 55% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub latency_ms: u64,
    pub name: String,
    pub outcome: EngineOutcome,
    pub result_count: u32,
}

/// `engine_warnings[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EngineWarning {
    pub code: EngineWarningCode,
    pub engine: String,
    pub message: String,
}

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

/// `query_understanding`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct QueryUnderstanding {
    pub compound_terms: Vec<String>,
    /// present in 100% of parent instances and nullable — required key, value may be null
    pub date_hint: Option<DateHint>,
    pub entities: Vec<String>,
    pub intent: Vertical,
    pub is_brand_collision_prone: bool,
    pub language: String,
    pub rewrites: Vec<String>,
}

/// `results[].evidence_score.components`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EvidenceComponents {
    pub base_rrf: f64,
    pub context_cosine: f64,
    /// present in 21% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_encoder: Option<f64>,
    pub domain_quality: f64,
    pub engine_consensus: u32,
    pub lexical_alignment: f64,
    pub rare_terms: f64,
    pub recency_boost: f64,
}

/// `results[].evidence_score`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EvidenceScore {
    pub components: EvidenceComponents,
    pub explanation: String,
    pub r#final: f64,
}

/// `results[].freshness_signal`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FreshnessSignal {
    pub confidence: FreshnessConfidence,
    pub inferred: bool,
    pub published_date: String,
}

/// `results[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchResultItem {
    /// source-derived, never captured: the binary asset URL on an image result. Its presence is what makes a result an image result
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,
    /// source-derived, never captured: alt text for the asset, when the engine gives one
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_alt: Option<String>,
    /// source-derived, never captured: a preview-sized copy of an image result's asset
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    /// source-derived, never captured: pixel width, present only together with `height`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// source-derived, never captured: pixel height, present only together with `width`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// source-derived, never captured: the time the stored answer was captured. Absent unless this result came from storage
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_at: Option<String>,
    /// present in 12% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_from_snippet: Option<bool>,
    /// present in 4% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_truncated: Option<bool>,
    /// source-derived, never captured: the page body, present only when the caller asked for
    /// it (`include_full_markdown`) and the page was read. Reading is a separate tier from
    /// dispatch, so a fast-tier search never carries this key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markdown_content: Option<String>,
    pub evidence_score: EvidenceScore,
    /// present in 12% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetch_failed: Option<FetchFailedReason>,
    /// present in 77% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freshness_signal: Option<FreshnessSignal>,
    /// present in 38% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_date: Option<String>,
    pub relevance_score: f64,
    pub snippet: String,
    pub title: String,
    pub url: String,
}

/// `(root)`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchOutput {
    /// present in 10% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand_collision_warning: Option<BrandCollisionWarning>,
    /// present in 10% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citations: Option<Vec<Citation>>,
    pub engine_pool: EnginePool,
    pub engine_telemetry: Vec<EngineTelemetry>,
    pub engine_warnings: Vec<EngineWarning>,
    pub engines_used: Vec<String>,
    /// present in 10% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Vec<EvidenceItem>>,
    pub fetch_time_ms: u64,
    /// present in 5% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<ImageItem>>,
    pub queries_executed: Vec<String>,
    pub query: String,
    pub query_understanding: QueryUnderstanding,
    /// REQUIRED-BY-CAPTURE, OPTIONAL-BY-SOURCE (see FORCE_OPTIONAL): every captured run carried it only because none produced `ok`. Absent is valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<SearchStatusReason>,
    pub response_time_ms: u64,
    pub results: Vec<SearchResultItem>,
    pub search_time_ms: u64,
    pub status: SearchStatus,
    pub total_time_ms: u64,
    /// present in 39% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}
