//! Closed value sets, from `docs/protocol.md`.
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
/// The first three are timeouts in one sense, but they mean different things: the
/// per-fetch stage ran out, the single fetch ran out, or the whole call's
/// deadline ran out. The distinction matters because only the last one is a
/// property of the caller's budget rather than the page.
///
/// The last three are source-derived: the reference reports this field as free text,
/// so the classes below are the non-timeout outcomes this build distinguishes. They
/// are a closed set rather than the reference's prose because a caller branches on
/// them — a challenge, an HTTP status and a transport error are different answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FetchFailedReason {
    StageTimeout,
    Timeout,
    TotalTimeout,
    /// An anti-bot interstitial the ladder could not clear.
    BlockedByChallenge,
    /// The origin answered with a non-success status.
    HttpStatus,
    /// Anything else: a transport error, a missing browser, an unreadable body.
    Error,
}

/// How much work one `search` call may do.
///
/// A request-side value, not a wire field: it decides whether the answer comes from the
/// cache, whether the engines are asked, and whether result pages are read. The default is
/// [`SearchDepth::Balanced`] — engines plus the full ranking, no page reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SearchDepth {
    /// The answer cache only. A miss is an empty answer with a notice, never a dispatch.
    UltraFast,
    /// Engines only: no page reading, so `fetch_time_ms` is always zero.
    Fast,
    /// The default: engines, fusion, filters and the full score decomposition.
    #[default]
    Balanced,
    /// Balanced plus reading the top result pages for evidence.
    Deep,
}

impl SearchDepth {
    /// Parse the wire spelling (`ultra-fast`, `fast`, `balanced`, `deep`).
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "ultra-fast" | "ultrafast" => Self::UltraFast,
            "fast" => Self::Fast,
            "balanced" => Self::Balanced,
            "deep" => Self::Deep,
            _ => return None,
        })
    }

    /// The wire spelling, used in notices and refusals.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UltraFast => "ultra-fast",
            Self::Fast => "fast",
            Self::Balanced => "balanced",
            Self::Deep => "deep",
        }
    }

    /// Whether this tier may read result pages at all.
    pub const fn reads_pages(self) -> bool {
        !matches!(self, Self::UltraFast | Self::Fast)
    }
}

/// A relative date window for `search`.
///
/// Resolved to a `from_date` bound against the current UTC day. A caller with exact dates
/// uses `from_date` / `to_date` instead; this is the coarse spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimeRange {
    Day,
    Week,
    Month,
    Year,
}

impl TimeRange {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "day" => Self::Day,
            "week" => Self::Week,
            "month" => Self::Month,
            "year" => Self::Year,
            _ => return None,
        })
    }

    /// How many days back the window starts. Months are thirty days and a year is 365 —
    /// these are search-window bounds, not calendar arithmetic.
    pub const fn days(self) -> i64 {
        match self {
            Self::Day => 1,
            Self::Week => 7,
            Self::Month => 30,
            Self::Year => 365,
        }
    }
}

/// How much work a `fetch` call may do for one URL.
///
/// Request-side: `cache` never leaves the machine, `default` runs the ladder, and `stealth` is
/// recognised for compatibility but refused by this build's browser policy (a managed Chrome for
/// Testing build with no fingerprint hardening).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FetchMode {
    /// Serve the stored copy, stale or not, and never touch the network.
    Cache,
    /// The ordinary ladder: cache when fresh, HTTP, then a browser when the page needs one.
    #[default]
    Default,
    /// Read statically first, then escalate into a hardened browser (`stealth.md`).
    Stealth,
}

impl FetchMode {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "cache" => Self::Cache,
            "default" => Self::Default,
            "stealth" => Self::Stealth,
            _ => return None,
        })
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cache => "cache",
            Self::Default => "default",
            Self::Stealth => "stealth",
        }
    }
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
    /// Known-shape extraction with `named_schema`. A caller-supplied JSON Schema is refused.
    Schema,
    /// Tables, definitions, charts, key-value pairs and JSON-LD in one object.
    Structured,
    /// Brand identity: names, marks, colours, fonts and social links.
    Brand,
    /// The page's own shape, for the sites this build knows (GitHub, Stack Exchange, documentation,
    /// Reddit, YouTube, Amazon). See `docs/spec/site-extractors.md`.
    Site,
}

/// What a diff hunk did.
///
/// A closed set in `docs/protocol.md`, so it is an enum rather than a string: a caller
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
    /// because a page whose frame arrived before its content is not a source.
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
