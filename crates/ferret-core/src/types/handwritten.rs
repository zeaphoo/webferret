//! Types the capture could not see.
//!
//! Everything here is **source-derived**: it comes from the reference
//! implementation (`src/types.ts`) rather than from an observed response,
//! because no fixture triggered the path. `design.md` D6 and the Risks section
//! require these to be marked, so the snapshot check can treat them as
//! unverified rather than silently trusting them.
//!
//! When a fixture eventually exercises one of these shapes, move the type into
//! the generated module and delete it from here.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `query_understanding.date_hint` — `null` in all 41 captured runs.
///
/// Source-derived: `{ fromDate?: string; toDate?: string } | null`. The capture
/// only ever saw `null`, so the two inner keys are unverified.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DateHint {
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "fromDate")]
    pub from_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "toDate")]
    pub to_date: Option<String>,
}

/// An entry of search's `images[]`, produced by image-vertical engines.
///
/// Source-derived: search never returned this array in the capture (0% presence
/// across 41 runs). Note the trap this type exists to document — fetch's
/// `images[]` is a `Vec<String>` of asset URLs, while search's is an array of
/// these objects. The two tools share the field name and nothing else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImageItem {
    /// The binary asset URL.
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    /// The result page the image was found on.
    pub source_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    /// Both dimensions are present together or both absent; the reference drops
    /// a partial pair at parse time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Which image engine surfaced it, so callers can de-duplicate across
    /// engines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}
