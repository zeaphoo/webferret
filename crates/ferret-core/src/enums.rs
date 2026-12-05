//! Closed value sets, from `contracts/enums.md`.
//!
//! Every type here is a value domain the capture observed to be closed. Adding a
//! variant is a contract change and needs a spec delta in
//! `core/response-contract`.
//!
//! `#[non_exhaustive]` is applied only where the reference source implies values
//! the 71-call capture never triggered — a `match` on those must keep a wildcard
//! arm, which is exactly the property we want while coverage is incomplete.
//! See `design.md` (Risks: unexercised source-derived variants).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `status` on a search response.
///
/// `ok` — results, no engine failed. `partial` — results, some engine failed.
/// `empty` — no results and every engine answered cleanly with nothing.
/// `failed` — no results and at least one engine failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchStatus {
    Ok,
    Partial,
    Empty,
    Failed,
}

/// Why a search ended in the state it did. Only present alongside `status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SearchStatusReason {
    /// Some engines failed but results were returned.
    SomeEnginesFailed,
    /// Every engine's results were dropped as off-topic.
    OffQuery,
    /// Every engine failed.
    AllEnginesFailed,
    /// Engines answered, none had anything.
    NoResults,
}

/// Search vertical chosen by the intent router.
///
/// Also the value domain of `query_understanding.intent`, which is why it is one
/// enum rather than two: the intent the router picked is reported verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Vertical {
    General,
    News,
    Code,
    Docs,
    Papers,
    Images,
}

/// Per-engine outcome reported in `engine_telemetry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EngineOutcome {
    Ok,
    Error,
    /// The engine was resting after a failure, or paced out of the budget, so no
    /// request was sent. Present in the reference source; not triggered by the
    /// capture.
    Skipped,
}

/// Machine-readable reason an engine did not contribute.
///
/// `http_429` / `http_400` carry the upstream status because callers branch on
/// rate limiting differently from a generic error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EngineWarningCode {
    Error,
    Timeout,
    OffQuery,
    #[serde(rename = "http_429")]
    Http429,
    #[serde(rename = "http_400")]
    Http400,
}

/// Why a result's page body is missing from a search response.
///
/// All three are timeouts in one sense, but they mean different things: the
/// per-fetch stage ran out, the single fetch ran out, or the whole call's
/// deadline ran out. The distinction matters because only the last one is a
/// property of the caller's budget rather than the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FetchFailedReason {
    StageTimeout,
    Timeout,
    TotalTimeout,
}

/// Which tier served a successful fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FetchMethod {
    Cache,
    Http,
    /// TLS/JA3/JA4 fingerprint impersonation. Source-derived: no fixture
    /// triggered this tier in the capture.
    TlsImpersonation,
    Browser,
    /// The Reddit JSON API path. Source-derived, same caveat.
    RedditApi,
}

/// How deep a research call goes.
///
/// Also the input's `depth` field: the reference's schema declares the same three values on the
/// way in and reports the resolved one on the way out, and `depth` is surveyed as a closed set by
/// the contract.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ResearchDepth {
    Quick,
    #[default]
    Standard,
    Comprehensive,
}

impl ResearchDepth {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Standard => "standard",
            Self::Comprehensive => "comprehensive",
        }
    }
}

/// What kind of question a research call was asked.
///
/// The capture proves `concept`, `how-to` and `comparison`; `general` is the fallback for
/// everything else and appears only when the decomposition found no template to apply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum ResearchQueryType {
    Comparison,
    /// `how-to` on the wire: the reference's own tag, with a hyphen, not `how_to`.
    HowTo,
    Concept,
    #[default]
    General,
}

/// Why a research candidate was dropped.
///
/// `ShellContent` comes from the fetch's own verdict, the rest from the three gates. Listed in
/// full because a caller filtering the audit trail branches on these strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum SourceRejectReason {
    Homepage,
    Serp,
    SocialPromo,
    LowContent,
    LowOverlap,
    NegativeScore,
    ShellContent,
}

impl SourceRejectReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Homepage => "homepage",
            Self::Serp => "serp",
            Self::SocialPromo => "social-promo",
            Self::LowContent => "low-content",
            Self::LowOverlap => "low-overlap",
            Self::NegativeScore => "negative-score",
            Self::ShellContent => "shell-content",
        }
    }
}

/// Which gate dropped it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum SourceRejectStage {
    UrlShape,
    ContentGate,
    ScoreFloor,
    ShellContent,
}

impl SourceRejectStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UrlShape => "url-shape",
            Self::ContentGate => "content-gate",
            Self::ScoreFloor => "score-floor",
            Self::ShellContent => "shell-content",
        }
    }
}

/// How sure a cross-reference is: two sources agreeing, or three or more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ResearchConfidence {
    High,
    Medium,
}

/// Where a watched URL stands.
///
/// The capture proves `active` and `paused`. `errored` is source-derived from the
/// reference's `WatchJobStatus`; no code path in either implementation sets it, and it
/// is listed so a row written by the reference round-trips instead of failing to parse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WatchJobStatus {
    #[default]
    Active,
    Paused,
    /// Source-derived: never set, so a stored row that says `errored` still reads.
    Errored,
}

/// What the agent was doing in one step.
///
/// All five appear in the reference's `AgentStep` union. The capture proves `plan`, `search`,
/// `fetch` and `synthesize`; `extract` appears only on the `schema` path, which this build does
/// not implement — it is listed source-derived so a step list written by the reference round-trips
/// instead of failing to parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AgentStepAction {
    Plan,
    Search,
    Fetch,
    /// Source-derived: the `schema` extraction step, which this build refuses by name.
    Extract,
    Synthesize,
}

/// Which extraction an `extract` call asked for.
///
/// The capture proves `metadata`, `tables` and `selector`. The other three are
/// source-derived from the reference's input type and are listed so that a caller
/// naming one gets a typed value rather than a string this port cannot interpret:
/// they are recognised, and unimplemented ones are reported as such.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ExtractMode {
    /// The reference's default when a caller names no mode.
    #[default]
    Selector,
    Tables,
    Metadata,
    /// Source-derived: not implemented in this build.
    Schema,
    /// Source-derived: not implemented in this build.
    Structured,
    /// Source-derived: not implemented in this build.
    Brand,
}

/// What a diff hunk did.
///
/// A closed set in `contracts/enums.md`, so it is an enum rather than a string: a caller
/// switching on it should get a compile error when the set grows, not a silent branch miss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DiffChangeType {
    Added,
    Removed,
    Modified,
}

/// How complete the extracted body was judged to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContentLevel {
    /// Some content, but the page looked like an unrendered shell.
    Partial,
    Full,
    /// The page's frame arrived and its content never did.
    ///
    /// Source-derived: the captures never produced one, because a capture only happens when a
    /// page settles. The variant exists so a row written by the reference round-trips, and
    /// because `research` excludes shells from its sources by name.
    Shell,
}

/// Why a completeness level was assigned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContentReason {
    ThinContent,
    ContentVerified,
}

/// What settled the completeness judgement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettledBy {
    /// The call's budget ran out before a definitive answer.
    Budget,
    /// A probe returned a definitive answer.
    Probe,
}

/// Coarse class of an anti-bot challenge.
///
/// `behavioral` is the only class the capture triggered. The reference
/// categorises more; a wildcard arm is mandatory until fixtures cover them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ChallengeClass {
    Behavioral,
    /// No challenge was detected at all.
    None,
}

/// How a challenge was solved. Always `null` on a block: no rung of the ladder
/// cleared it. Modelled as an enum rather than a bool so the ladder's identity
/// travels with the success.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SolveMethod {
    None,
    AutoPass,
    AiSolve,
    HumanSolve,
    CdpDirect,
}

/// Confidence attached to a freshness signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FreshnessConfidence {
    /// Date parsed out of the page itself.
    Extracted,
    /// Date inferred from surrounding evidence.
    Inferred,
    High,
    Low,
}

/// The `stage` field of an error envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Stage {
    Search,
    Fetch,
    Crawl,
    Cache,
    Extract,
    FindSimilar,
    Research,
    Agent,
    Diff,
    Watch,
}
