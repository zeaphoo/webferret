//! Wire types for the `diff` tool.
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

/// `hunks[]`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DiffHunk {
    pub after: String,
    pub before: String,
    pub change_type: DiffChangeType,
}

/// `summary`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DiffSummary {
    pub added_lines: i64,
    pub modified_lines: i64,
    pub removed_lines: i64,
    pub total_changed_chars: i64,
}

/// `(root)`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DiffOutput {
    pub changed: bool,
    /// present in 17% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hunks: Option<Vec<DiffHunk>>,
    pub summary: DiffSummary,
    /// present in 50% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unified_diff: Option<String>,
}
