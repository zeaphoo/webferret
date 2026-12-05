//! Types the capture could not see.
//!
//! Everything here is **source-derived**: it comes from the reference
//! implementation (`src/types.ts`) rather than from an observed response,
//! because no fixture triggered the path. `design.md` D6 and the Risks section
//! require these to be marked, so the parity check can treat them as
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

/// One gap a research brief reports.
///
/// Two shapes on the wire, with no discriminator: a sentence about a question the sources did
/// not answer (`Limited coverage for: "…"`), or a named entity no sub-query was planned for. An
/// untagged enum reads both; a struct would reject one of them, and a `Vec<String>` would lose
/// the entity's reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ResearchGap {
    Text(String),
    Entity { entity: String, reason: String },
}

/// One quoted comparison sentence from a research source.
///
/// Hand-written, not capture-derived: the comparison section appears in one capture and both of
/// its arrays are empty there, because the reference's own search returned decoy pages for that
/// question and nothing in them paired an entity with a comparison term. The shape below is the
/// reference's `ComparisonTradeoff`, and the port produces it on real sources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ComparisonTradeoff {
    /// The sentence, quoted from the source.
    pub text: String,
    /// 0-based index into the output `sources` array.
    pub source_index: i64,
    /// The comparison keyword that made the sentence a tradeoff.
    pub term: String,
}
