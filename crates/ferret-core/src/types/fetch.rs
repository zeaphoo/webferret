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

/// One browser action, as a caller asks for it.
///
/// Actions run in order on the rendered page, after navigation and before the body is read. A
/// failed action is recorded and the run continues: the page may still be worth returning, and a
/// caller that wanted "click this, then read" should not lose the read because a selector moved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BrowserAction {
    /// Click the first element matching a CSS selector.
    Click { selector: String },
    /// Focus the first element matching a selector and type into it.
    Type { selector: String, text: String },
    /// Sleep, capped at 10 seconds.
    Wait { ms: u64 },
    /// Wait for a selector to appear, up to `timeout` milliseconds (default 5000).
    WaitFor {
        selector: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout: Option<u64>,
    },
    /// Scroll the window by `amount` pixels in `direction` (default: one viewport down).
    Scroll {
        #[serde(default)]
        direction: ScrollDirection,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        amount: Option<u32>,
    },
    /// Capture a full-page PNG and return it as base64 in this action's result.
    Screenshot,
    /// Set the files of a file input. Paths are read by the browser, not by this process.
    Upload {
        selector: String,
        files: Vec<String>,
    },
    /// Dispatch an HTML5 drag from one selector to another.
    Drag { from: String, to: String },
    /// Click a selector that starts a download, and return the file it produced.
    Download { selector: String },
}

impl BrowserAction {
    /// The wire name of this action's type, used in `action_results[]`.
    pub fn type_name(&self) -> &'static str {
        match self {
            BrowserAction::Click { .. } => "click",
            BrowserAction::Type { .. } => "type",
            BrowserAction::Wait { .. } => "wait",
            BrowserAction::WaitFor { .. } => "wait_for",
            BrowserAction::Scroll { .. } => "scroll",
            BrowserAction::Screenshot => "screenshot",
            BrowserAction::Upload { .. } => "upload",
            BrowserAction::Drag { .. } => "drag",
            BrowserAction::Download { .. } => "download",
        }
    }
}

/// Which way a scroll goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScrollDirection {
    #[default]
    Down,
    Up,
}

/// A file a `download` action captured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DownloadedFile {
    /// The file's name as the browser saved it.
    pub filename: String,
    /// Size in bytes, so a caller can decide before decoding.
    pub bytes: u64,
    /// The file's bytes, base64.
    pub base64: String,
}

/// One action's outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ActionResult {
    pub action_index: u32,
    /// The action's `type` value.
    #[serde(rename = "type")]
    pub action_type: String,
    pub success: bool,
    /// present when the action failed: the browser's own sentence
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// present for a `screenshot` action: full-page PNG, base64
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<String>,
    /// present for a `download` action: the file the click produced
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<DownloadedFile>,
}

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
    /// source-derived: which extraction produced `markdown` — absent for the generic readability
    /// pass, `site:<name>` when a site extractor did (`site:github`, `site:mdn`, …)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extractor: Option<String>,
    /// source-derived: present only when the request carried `actions`. One entry per action, in
    /// request order, whether it succeeded or not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_results: Option<Vec<ActionResult>>,
    /// source-derived: present only when the request asked for `screenshot`. Full-page PNG, base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<String>,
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
