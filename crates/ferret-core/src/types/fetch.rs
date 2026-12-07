//! Wire types for the `fetch` tool.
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

/// `content_completeness`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ContentCompleteness {
    pub level: ContentLevel,
    pub reason: ContentReason,
    pub settled_by: SettledBy,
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

/// `metadata`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PageMetadata {
    /// present in 10% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// present in 27% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_url: Option<String>,
    /// present in 13% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// present in 43% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// present in 43% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// present in 40% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub og_image: Option<String>,
    /// present in 40% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub og_type: Option<String>,
    /// present in 57% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// source-derived: present only when the call asked for a section. `true` means the section
    /// was found and the markdown is it; `false` means it was not found, and the markdown is empty
    /// rather than the whole page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_matched: Option<bool>,
}

/// `(root)`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FetchOutput {
    /// source-derived, never captured: the capture time of a served cache row (`YYYY-MM-DD HH:MM:SS`, UTC). Absent unless `fetch_method` is `cache`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_at: Option<String>,
    pub cached: bool,
    /// present in 7% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge_class: Option<ChallengeClass>,
    /// present in 27% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_completeness: Option<ContentCompleteness>,
    /// present in 80% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    /// present in 20% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// present in 73% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Vec<EvidenceItem>>,
    /// present in 3% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetch_failed: Option<String>,
    /// present in 80% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetch_method: Option<FetchMethod>,
    /// present in 93% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    pub images: Vec<String>,
    pub links: Vec<String>,
    pub markdown: String,
    pub metadata: PageMetadata,
    /// present in 80% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_time_ms: Option<u64>,
    /// tri-state — see [`TriState`]: key absent when the failure was not a challenge, `null` when a challenge blocked the page, a method when one cleared it
    #[serde(default, skip_serializing_if = "TriState::is_absent")]
    pub solve_method: TriState<SolveMethod>,
    pub title: String,
    pub url: String,
}
