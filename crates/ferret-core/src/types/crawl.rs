//! Wire types for the `crawl` tool.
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

/// `links[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CrawlLink {
    pub from: String,
    pub to: String,
}

/// `pages[].content_completeness`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ContentCompleteness {
    pub level: ContentLevel,
    pub reason: ContentReason,
    pub settled_by: SettledBy,
}

/// `pages[].evidence[].source_span`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CrawlEvidenceSpan {
    pub end: u64,
    pub start: u64,
}

/// `pages[].evidence[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CrawlEvidence {
    pub citation_id: String,
    pub excerpt: String,
    pub score: f64,
    /// present in 100% of parent instances and nullable — required key, value may be null
    pub section_heading: Option<String>,
    pub source_span: CrawlEvidenceSpan,
    pub title: String,
    pub url: String,
}

/// `pages[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CrawlPage {
    /// present in 67% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_completeness: Option<ContentCompleteness>,
    pub depth: i64,
    /// REQUIRED-BY-CAPTURE, OPTIONAL-BY-SOURCE (see FORCE_OPTIONAL): every captured run carried it only because none produced `ok`. Absent is valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Vec<CrawlEvidence>>,
    pub markdown: String,
    pub title: String,
    pub url: String,
}

/// `(root)`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CrawlOutput {
    pub crawled: i64,
    /// present in 20% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<CrawlLink>>,
    pub pages: Vec<CrawlPage>,
    pub response_time_ms: u64,
    pub total_found: i64,
    /// source-derived: the URL-only answer for `strategy: map`, in discovery order. Absent for
    /// a page crawl, and absent from every capture because no captured call used `map`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub urls: Option<Vec<String>>,
    /// source-derived: whether a sitemap answered and contributed seeds. Present only for the
    /// strategies that consult one (`sitemap`, `map`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sitemap_found: Option<bool>,
}
