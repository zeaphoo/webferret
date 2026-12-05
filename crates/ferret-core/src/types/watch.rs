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

/// `changes_since_last[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChangeReport {
    /// source-derived, never captured: the hash the job held before this check. Present only when `changed` is true, and never captured because no captured check found a change
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_hash: Option<String>,
    /// source-derived, never captured: a line count of the new body. A watch keeps no old bodies, so this is a count of one side — the reference's own comment calls it an approximation
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_summary: Option<String>,
    /// source-derived, never captured: set when the check could not run. `changed` is then false and says nothing about the page
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub changed: bool,
    /// REQUIRED-BY-CAPTURE, OPTIONAL-BY-SOURCE (see FORCE_OPTIONAL): every captured run carried it only because none produced `ok`. Absent is valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_hash: Option<String>,
    pub url: String,
}

/// `jobs[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WatchJob {
    /// source-derived, never captured: the CSS selector the caller scoped the watch to. Persisted for forward compatibility; the diff it would scope is not implemented
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    pub created_at: i64,
    pub id: String,
    pub interval_seconds: i64,
    /// present in 50% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check_at: Option<i64>,
    /// present in 50% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_content_hash: Option<String>,
    pub notification: String,
    pub staleness_seconds: i64,
    pub status: WatchJobStatus,
    pub url: String,
}

/// `(root)`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WatchOutput {
    /// present in 15% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes_since_last: Option<Vec<ChangeReport>>,
    /// present in 38% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// present in 46% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<WatchJob>,
    pub jobs: Vec<WatchJob>,
    /// present in 38% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}
