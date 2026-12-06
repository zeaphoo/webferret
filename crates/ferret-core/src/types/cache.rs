//! Wire types for the `cache` tool.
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

/// `changes[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChangeReport {
    /// source-derived, never captured: the hash of the body the store held before the re-fetch. Present only when `changed` is true
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_hash: Option<String>,
    /// source-derived, never captured: a one-line count of what changed, in lines — `N lines added, N lines removed, N lines modified`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_summary: Option<String>,
    pub changed: bool,
    /// OPTIONAL-BY-SOURCE: the hash the store holds for the entry, which is the *previous* body's hash, not the one just fetched
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_hash: Option<String>,
    /// OPTIONAL-BY-SOURCE: set when the re-fetch or the comparison failed for this entry; `changed` is then false and says nothing about the page
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub url: String,
}

/// `results[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CacheResultItem {
    pub fetched_at: String,
    pub markdown: String,
    pub title: String,
    pub url: String,
}

/// `stats`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CacheStats {
    pub newest: String,
    pub oldest: String,
    pub total_size_mb: f64,
    pub total_urls: i64,
}

/// `(root)`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CacheOutput {
    /// source-derived, never captured: how many rows a filtered `clear` removed. No capture performed a destructive clear against the baseline store, so the field is documented from the source rather than observed
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleared: Option<i64>,
    /// present in 10% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<ChangeReport>>,
    /// present in 10% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// present in 70% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<Vec<CacheResultItem>>,
    /// present in 20% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<CacheStats>,
}
