//! The error envelope and its projections.
//!
//! The reference ships **two different failure shapes**, chosen by surface, and
//! both are contract (`specs/core/response-contract`, "Failure shapes differ
//! between the CLI and MCP surfaces"):
//!
//! - **MCP** discards the tool payload and returns a stage envelope:
//!   `{ error, error_reason, stage, hint? }`, where `error` is a machine code.
//! - **CLI** returns the tool's own payload with `error` holding a prose message.
//!
//! There is no wrapper type for the CLI shape because there is no wrapper in the
//! wire format: a failed `fetch` over the CLI *is* a [`FetchOutput`] with `error`
//! set and an empty body. Introducing a newtype would have modelled a distinction
//! the wire does not carry. What matters, and what [`ErrorCode`] vs
//! [`ToolError::reason`] encode, is that a machine code and a human message are
//! different things.
//!
//! # Machine failure vs page failure
//!
//! [`ErrorCode::is_machine_failure`] splits "this host cannot do it" from "this
//! page cannot be read". The distinction is not cosmetic: only a page failure may
//! settle a cache read (`specs/core/cache-semantics`). A missing browser engine
//! must not make a page look permanently unreadable.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::enums::Stage;
use crate::types::SearchOutput;

/// Stable machine-readable failure code.
///
/// The reference emits these as free-form strings with no formal union. This enum
/// closes the set the port produces, which is a deliberate strengthening: a typo
/// in a code becomes a compile error instead of a caller's fallback branch never
/// firing. Deserializing a code the reference emits but this enum lacks fails
/// loudly, which is the desired behaviour during the parity phase — the fixture
/// that triggers it is a fixture to add, not a case to swallow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ErrorCode {
    // ---- caller errors -------------------------------------------------
    InvalidInput,
    InvalidUrl,
    InvalidFormat,

    // ---- machine failures: this host cannot do it ----------------------
    /// No browser engine installed, or it failed to launch.
    BrowserUnavailable,
    /// The TLS-impersonation backend is not installed for this platform.
    TlsTierUnavailable,
    /// The browser tier launched but the page could not be driven.
    PlaywrightFetchFailed,
    /// The embedding or rerank model is not available.
    ModelUnavailable,

    // ---- page failures: this page cannot be read -----------------------
    /// An anti-bot challenge that no rung of the ladder cleared.
    BlockedByChallenge,
    /// The origin returned an error status; see `http_status`.
    HttpStatus,
    /// The origin answered not-modified against a conditional request.
    NotModified,
    /// The response exceeded the configured byte cap.
    TooLarge,
    /// The page loaded and the extractor found no usable body.
    EmptyContent,
    /// The target address was refused by the SSRF guard.
    SsrfBlocked,

    // ---- deadline failures: the caller's budget, not the page ----------
    Timeout,
    StageTimeout,
    TotalTimeout,

    // ---- tool-level failures -------------------------------------------
    CacheMiss,
    NotFound,
    NoResults,
    NoContent,
    NoTablesDetected,
    NoLexicalMatch,
    OffQuery,
    UnsupportedCategory,
    FetchFailed,
    CrawlFailed,
    ExtractFailed,
    FindSimilarFailed,
    ResearchFailed,
    AgentFailed,
    DiffFailed,
    WatchFailed,
}

impl ErrorCode {
    /// True when the failure is a property of the host, not of the target.
    ///
    /// Only this class must never settle a cache read: installing the missing
    /// component makes the same page readable, so caching the failure would make
    /// a fix invisible.
    ///
    /// Deadlines are deliberately **excluded**. A timeout is a property of the
    /// call that hit it, but it still does not settle a read — the caller's own
    /// budget is the reason, and a retry with more time may succeed. Encoding it
    /// as "machine" would be wrong in the other direction, so it is its own
    /// category and the cache rule asks
    /// [`ErrorCode::settles_a_read`] instead.
    pub const fn is_machine_failure(self) -> bool {
        matches!(
            self,
            ErrorCode::BrowserUnavailable
                | ErrorCode::TlsTierUnavailable
                | ErrorCode::PlaywrightFetchFailed
                | ErrorCode::ModelUnavailable
        )
    }

    /// True when the failure is a property of the target page itself.
    pub const fn is_page_failure(self) -> bool {
        matches!(
            self,
            ErrorCode::BlockedByChallenge
                | ErrorCode::HttpStatus
                | ErrorCode::NotModified
                | ErrorCode::TooLarge
                | ErrorCode::EmptyContent
                | ErrorCode::SsrfBlocked
        )
    }

    /// Whether a failure of this code may be cached as a finished read.
    ///
    /// Only a page failure qualifies. Machine failures and deadline failures are
    /// transient from the page's point of view, and caching them would outlive
    /// the condition that caused them.
    pub const fn settles_a_read(self) -> bool {
        self.is_page_failure()
    }
}

/// The internal failure every tool produces before a surface renders it.
///
/// `reason` is free-form prose: it is the one part of a failure allowed to be
/// reworded. Everything a caller branches on lives in `code` and `stage`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code:?} at {stage:?}: {reason}")]
pub struct ToolError {
    pub code: ErrorCode,
    pub reason: String,
    pub stage: Stage,
    pub hint: Option<String>,
}

impl ToolError {
    pub fn new(code: ErrorCode, stage: Stage, reason: impl Into<String>) -> Self {
        Self {
            code,
            reason: reason.into(),
            stage,
            hint: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Render for the MCP surface: machine code in `error`, prose in
    /// `error_reason`, plus the stage.
    pub fn to_stage_envelope(&self) -> StageEnvelope {
        StageEnvelope {
            error: self.code,
            error_reason: self.reason.clone(),
            stage: self.stage,
            hint: self.hint.clone(),
        }
    }
}

/// Exactly what the MCP transport returns for a failed tool call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StageEnvelope {
    /// Machine code. Never prose.
    pub error: ErrorCode,
    /// Human-readable explanation, free to be reworded.
    pub error_reason: String,
    pub stage: Stage,
    /// Present only when the failure has a known fix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl From<ToolError> for StageEnvelope {
    fn from(e: ToolError) -> Self {
        e.to_stage_envelope()
    }
}

/// The CLI's search failure: the normal payload, with `status` already `failed`.
///
/// There is no separate envelope. Exposed as a function rather than a type so the
/// fact cannot be forgotten — a `SearchOutput` that says `failed` needs no second
/// representation.
pub fn cli_search_failed(output: &SearchOutput) -> bool {
    output.status == crate::enums::SearchStatus::Failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_envelope_omits_hint_when_absent() {
        let err = ToolError::new(
            ErrorCode::HttpStatus,
            Stage::Fetch,
            "Upstream returned HTTP 404",
        );
        let json = serde_json::to_value(err.to_stage_envelope()).unwrap();
        let obj = json.as_object().unwrap();

        assert_eq!(obj.get("error").unwrap(), "http_status");
        assert_eq!(
            obj.get("error_reason").unwrap(),
            "Upstream returned HTTP 404"
        );
        assert_eq!(obj.get("stage").unwrap(), "fetch");
        assert!(!obj.contains_key("hint"), "hint must be omitted, not null");
        assert_eq!(obj.len(), 3);
    }

    #[test]
    fn stage_envelope_carries_hint_when_present() {
        let err = ToolError::new(ErrorCode::BrowserUnavailable, Stage::Fetch, "no engine")
            .with_hint("run `ferret warmup --browser`");
        let json = serde_json::to_value(err.to_stage_envelope()).unwrap();
        assert_eq!(json.get("hint").unwrap(), "run `ferret warmup --browser`");
    }

    /// The two projections of one failure must differ in exactly the documented
    /// fields: the code/message swap.
    #[test]
    fn the_two_projections_differ_only_in_code_and_message() {
        let err = ToolError::new(
            ErrorCode::BlockedByChallenge,
            Stage::Fetch,
            "The site's bot protection served a challenge page",
        );

        let mcp = serde_json::to_value(err.to_stage_envelope()).unwrap();
        assert_eq!(mcp.get("error").unwrap(), "blocked_by_challenge");
        assert_eq!(
            mcp.get("error_reason").unwrap(),
            "The site's bot protection served a challenge page"
        );

        // The CLI shape puts the prose in `error` and has no code field at all.
        let cli = serde_json::json!({ "error": err.reason });
        assert!(cli.get("error_reason").is_none());
        assert!(cli.get("stage").is_none());
        assert_ne!(
            mcp.get("error").unwrap(),
            cli.get("error").unwrap(),
            "MCP `error` is a code; CLI `error` is the message"
        );
    }

    #[test]
    fn machine_failures_are_not_page_failures() {
        for code in [
            ErrorCode::BrowserUnavailable,
            ErrorCode::TlsTierUnavailable,
            ErrorCode::PlaywrightFetchFailed,
            ErrorCode::ModelUnavailable,
        ] {
            assert!(
                code.is_machine_failure(),
                "{code:?} should be a machine failure"
            );
            assert!(!code.is_page_failure());
            assert!(
                !code.settles_a_read(),
                "a machine failure must not settle a read"
            );
        }
    }

    #[test]
    fn page_failures_settle_a_read() {
        for code in [
            ErrorCode::BlockedByChallenge,
            ErrorCode::HttpStatus,
            ErrorCode::TooLarge,
            ErrorCode::EmptyContent,
        ] {
            assert!(code.is_page_failure(), "{code:?} should be a page failure");
            assert!(!code.is_machine_failure());
            assert!(code.settles_a_read());
        }
    }

    /// `NotModified` is the subtle one: it looks like a failure but it is a
    /// successful revalidation, so the stored body is reused. It is a page
    /// failure in the sense that it describes the origin's answer.
    #[test]
    fn not_modified_is_a_page_answer_and_settles() {
        assert!(ErrorCode::NotModified.is_page_failure());
        assert!(ErrorCode::NotModified.settles_a_read());
    }

    #[test]
    fn deadlines_settle_nothing() {
        for code in [
            ErrorCode::Timeout,
            ErrorCode::StageTimeout,
            ErrorCode::TotalTimeout,
        ] {
            assert!(
                !code.is_machine_failure(),
                "{code:?} is the caller's budget"
            );
            assert!(!code.is_page_failure());
            assert!(!code.settles_a_read(), "a deadline must not settle a read");
        }
    }
}
