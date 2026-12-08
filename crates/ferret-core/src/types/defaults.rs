//! `Default` implementations the wire types deliberately do not derive.
//!
//! No `Default` is derived on structs holding a closed enum, because a
//! default for `SearchStatus` would be an invented contract value — `ok` and
//! `failed` mean different things and neither is "the zero one".
//!
//! Two payloads are different: every field is optional, a collection or a primitive
//! with an obvious empty value, so a `Default` says something true ("nothing has
//! been observed yet") without inventing a semantic. They are written here rather
//! than in the payload files to keep the hand-written defaults together.

use super::extract::ExtractOutput;
use super::fetch::{ContentCompleteness, FetchOutput, PageMetadata};
use crate::tristate::TriState;

// `#[allow(clippy::derivable_impls)]`: written by hand so the default values sit
// next to the other explicit defaults here, rather than being hidden in a derive.
#[allow(clippy::derivable_impls)]
impl Default for PageMetadata {
    fn default() -> Self {
        Self {
            author: None,
            canonical_url: None,
            date: None,
            description: None,
            language: None,
            og_image: None,
            og_type: None,
            title: None,
            section_matched: None,
        }
    }
}

#[allow(clippy::derivable_impls)]
impl Default for FetchOutput {
    fn default() -> Self {
        Self {
            url: String::new(),
            title: String::new(),
            markdown: String::new(),
            metadata: PageMetadata::default(),
            links: Vec::new(),
            images: Vec::new(),
            cached: false,
            // Absent unless the row came from storage; see the generator's
            // EXTRA_FIELDS table for why this field is not in the capture.
            cached_at: None,
            content_hash: None,
            fetch_method: None,
            http_status: None,
            error: None,
            fetch_failed: None,
            challenge_class: None,
            // Absent, not present-null: nothing has been observed about a challenge.
            solve_method: TriState::Absent,
            response_time_ms: None,
            content_completeness: None,
            evidence: None,
            extractor: None,
            action_results: None,
            screenshot: None,
        }
    }
}

/// `ContentCompleteness` has three closed enums, so it gets no default either.
/// Provided as a constructor instead, which forces the caller to say which level
/// and why.
impl ContentCompleteness {
    pub fn new(
        level: crate::enums::ContentLevel,
        reason: crate::enums::ContentReason,
        settled_by: crate::enums::SettledBy,
    ) -> Self {
        Self {
            level,
            reason,
            settled_by,
        }
    }
}

impl Default for ExtractOutput {
    fn default() -> Self {
        Self {
            // A union-typed field: absent is `null`, which every mode overwrites.
            data: serde_json::Value::Null,
            mode: crate::ExtractMode::default(),
            source_url: None,
            error: None,
            response_time_ms: None,
            truncated: None,
            warnings: None,
        }
    }
}
