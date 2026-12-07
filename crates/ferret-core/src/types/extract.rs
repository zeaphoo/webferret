//! Wire types for the `extract` tool.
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

/// `(root)`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExtractOutput {
    pub data: serde_json::Value,
    /// present in 25% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub mode: ExtractMode,
    /// present in 75% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_time_ms: Option<u64>,
    /// present in 75% of parent instances — conditional: the key is absent when None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// source-derived: true when `max_tokens_out` cut the data. Absent otherwise, and absent
    /// from every capture because no captured call set a budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    /// source-derived: what the budget cut, in the caller's words. Present only with
    /// `truncated`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
}
