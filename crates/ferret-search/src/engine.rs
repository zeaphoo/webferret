//! The engine layer: one trait, one closed failure vocabulary, one registration
//! entry.
//!
//! An adapter owns exactly one decision — "turn a query into results or a typed
//! failure". Everything else (budgets, resting, fusion, telemetry) belongs to the
//! orchestrator. That split is what makes a captcha a normal value rather than an
//! exception: on a datacenter IP most calls end in a failure, and a failure that
//! has to be caught is a failure that eventually is not.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub type EngineFuture<'a> = Pin<Box<dyn Future<Output = EngineResult> + Send + 'a>>;
pub type EngineResult = Result<Vec<RawResult>, EngineFailure>;

impl RawResult {
    /// A result with every optional field absent, for tests and for adapters that have
    /// nothing to say about assets or dates.
    pub fn empty() -> Self {
        Self {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: String::new(),
            url: String::new(),
            snippet: String::new(),
            published_date: None,
            rank: 1,
        }
    }
}

/// An `Engine` handed over behind an `Arc`, so a service can hold one adapter and build
/// entries from it per request without cloning the adapter.
#[derive(Debug)]
pub struct Shared(pub Arc<dyn Engine>);

impl Engine for Shared {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        self.0.prepare()
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        self.0.search(query)
    }
}

/// A preparation step that produces nothing: making a transport ready.
pub type PrepareFuture<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// One search result as an adapter produces it, before fusion.
#[derive(Debug, Clone, PartialEq)]
pub struct RawResult {
    /// The asset URL, for a result produced by an image engine. Its presence is what
    /// makes the result an image result and what the payload's `images[]` is built from.
    pub image_url: Option<String>,
    /// A preview-sized copy, when the engine supplies one.
    pub thumbnail_url: Option<String>,
    /// Pixel dimensions, present only as a pair: one number cannot drive layout and half
    /// a pair is more confusing than none.
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub published_date: Option<String>,
    /// 1-based position within this engine's own list.
    pub rank: u32,
}

/// Everything an adapter is allowed to report as a failure.
///
/// A non-exhaustive open error type would let an adapter smuggle a message where
/// the orchestrator needs a decision. These four are the decisions: a challenge
/// may clear later, a rate limit has a cooldown, a timeout might succeed, an error
/// is just wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineFailure {
    /// An anti-bot interstitial. Must not be confused with "no results".
    Challenge(String),
    /// The upstream asked us to slow down.
    RateLimit {
        detail: String,
        retry_after_ms: Option<u64>,
    },
    /// Our budget ran out, not the remote's fault.
    Timeout(String),
    /// Anything else: a 5xx, a parse break, a transport reset.
    Error(String),
}

impl EngineFailure {
    pub fn reason(&self) -> FailureReason {
        match self {
            EngineFailure::Challenge(_) => FailureReason::Challenge,
            EngineFailure::RateLimit { .. } => FailureReason::RateLimit,
            EngineFailure::Timeout(_) => FailureReason::Timeout,
            EngineFailure::Error(_) => FailureReason::Error,
        }
    }

    pub fn detail(&self) -> &str {
        match self {
            EngineFailure::Challenge(s) | EngineFailure::Timeout(s) | EngineFailure::Error(s) => s,
            EngineFailure::RateLimit { detail, .. } => detail,
        }
    }
}

impl fmt::Display for EngineFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.reason().as_str(), self.detail())
    }
}

/// The stable, machine-readable half of [`EngineFailure`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FailureReason {
    Challenge,
    RateLimit,
    Timeout,
    Error,
}

impl FailureReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            FailureReason::Challenge => "challenge",
            FailureReason::RateLimit => "rate-limit",
            FailureReason::Timeout => "timeout",
            FailureReason::Error => "error",
        }
    }

    /// The inverse of [`Self::as_str`], beside it so the two cannot drift: a reverse table in another
    /// module is a second list of the same names.
    pub fn from_wire(raw: &str) -> Option<Self> {
        [
            FailureReason::Challenge,
            FailureReason::RateLimit,
            FailureReason::Timeout,
            FailureReason::Error,
        ]
        .into_iter()
        .find(|reason| reason.as_str() == raw)
    }
}

/// Source-quality tier, consumed by fusion weighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    High,
    Medium,
    Low,
}

impl Quality {
    pub const fn multiplier(self) -> f64 {
        match self {
            Quality::High => 1.0,
            Quality::Medium => 0.9,
            Quality::Low => 0.7,
        }
    }
}

/// How a request reached the origin.
///
/// A field, not a failure class: a caller branches on `challenge` / `rate-limit` /
/// `timeout` / `error`, and "which transport did it" changes how much to trust a
/// result rather than what happened to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Transport {
    /// Browser-shaped session: pinned TLS/HTTP2 profile, per-engine cookies.
    #[default]
    Tls,
    /// Plain HTTP. Reported rather than hidden, because it is usually why an engine
    /// soft-blocked.
    Plain,
}

impl Transport {
    pub const fn as_str(self) -> &'static str {
        match self {
            Transport::Tls => "tls",
            Transport::Plain => "plain",
        }
    }

    pub const fn is_degraded(self) -> bool {
        matches!(self, Transport::Plain)
    }
}

/// What a registered engine declares about itself.
#[derive(Debug, Clone)]
pub struct EngineEntry {
    /// Shared, not owned: dispatch needs to hand the same adapter to a task
    /// without cloning it, and adapters are stateless apart from their HTTP client.
    pub engine: Arc<dyn Engine>,
    /// Base weight fed into reciprocal-rank fusion.
    pub weight: f64,
    pub quality: Quality,
    /// True when the engine is only dispatched if the caller names it.
    pub opt_in: bool,
    /// True when the engine may contribute results but must not outvote the vertical's
    /// own engines. Recorded rather than dropped: without it a general engine's
    /// brand-collision answer can dominate a vertical that returned the right pages.
    pub secondary: bool,
}

impl EngineEntry {
    pub fn new<E: Engine + 'static>(engine: E) -> Self {
        Self {
            engine: Arc::new(engine),
            weight: 1.0,
            quality: Quality::Medium,
            opt_in: false,
            secondary: false,
        }
    }

    pub fn with_weight(mut self, weight: f64) -> Self {
        self.weight = weight;
        self
    }

    pub fn with_quality(mut self, quality: Quality) -> Self {
        self.quality = quality;
        self
    }

    pub fn with_opt_in(mut self, opt_in: bool) -> Self {
        self.opt_in = opt_in;
        self
    }

    pub fn opt_in(mut self) -> Self {
        self.opt_in = true;
        self
    }

    pub fn with_secondary(mut self, secondary: bool) -> Self {
        self.secondary = secondary;
        self
    }

    pub fn name(&self) -> &'static str {
        self.engine.name()
    }

    /// The effective fusion weight: declared weight shaped by observed quality, and
    /// damped for a secondary engine so it can add a signal without deciding the answer.
    pub fn effective_weight(&self) -> f64 {
        let base = self.weight * self.quality.multiplier();
        if self.secondary { base * 0.5 } else { base }
    }
}

/// What an adapter is asked for.
#[derive(Debug, Clone)]
pub struct EngineQuery {
    pub query: String,
    pub max_results: usize,
    pub language: Option<String>,
    pub country: Option<String>,
    /// Inclusive `YYYY-MM-DD` lower bound, from the query's own words ("last 3 days")
    /// or the caller's filters. `None` means the caller did not ask for a date bound,
    /// which is not the same as "no bound applies": an engine that cannot filter must
    /// not silently return undated results as if it had.
    pub from_date: Option<String>,
    /// Inclusive upper bound.
    pub to_date: Option<String>,
}

impl EngineQuery {
    pub fn new(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            max_results: 10,
            language: None,
            country: None,
            from_date: None,
            to_date: None,
        }
    }

    /// Apply a resolved date bound.
    pub fn with_dates(mut self, from: Option<String>, to: Option<String>) -> Self {
        self.from_date = from;
        self.to_date = to;
        self
    }
}

/// An engine adapter.
///
/// Hand-rolled boxed futures rather than `async-trait`: the trait has one method,
/// and keeping the allocation visible avoids a macro dependency for no benefit.
pub trait Engine: Send + Sync + fmt::Debug {
    /// Stable identifier used in telemetry, the ledger and warnings. Never localised.
    fn name(&self) -> &'static str;

    /// Dispatch one query. Implementations must classify every outcome into
    /// [`EngineFailure`] and must not panic on a non-200 response.
    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a>;

    /// Make the engine's transport ready, outside any query's budget.
    ///
    /// A browser-shaped session needs a warm-up visit before its first query, and
    /// that visit is preparation, not query work: charging it to the pool's soft
    /// deadline made a 3.5 s budget pay for two origin visits plus the search, so the
    /// first query of a process was regularly abandoned while still in flight. The
    /// pool calls this once, for every engine, before the clock starts.
    ///
    /// Idempotent and cheap after the first call. The default is a no-op for adapters
    /// whose client needs no preparation.
    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async {})
    }
}

/// What happened when one engine was asked.
#[derive(Debug, Clone)]
pub struct EngineOutcome {
    pub engine: String,
    pub results: Vec<RawResult>,
    pub failure: Option<EngineFailure>,
    pub latency_ms: u64,
    /// True when no request was sent because the engine was resting or paced.
    pub skipped: Option<SkipReason>,
    /// True when the engine was still in flight at the pool deadline and was
    /// abandoned. Its request keeps running; nothing waits for it.
    pub timed_out: bool,
    /// True when the engine ran but its results were dropped as off-query.
    pub off_query: bool,
    /// Which transport actually carried the request.
    pub transport: Transport,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkipReason {
    pub reason: FailureReason,
    pub cooldown_remaining_ms: u64,
}

impl EngineOutcome {
    pub fn ok(engine: impl Into<String>, results: Vec<RawResult>, latency_ms: u64) -> Self {
        Self {
            engine: engine.into(),
            results,
            failure: None,
            latency_ms,
            skipped: None,
            timed_out: false,
            off_query: false,
            transport: Transport::default(),
        }
    }

    pub fn failed(engine: impl Into<String>, failure: EngineFailure, latency_ms: u64) -> Self {
        Self {
            engine: engine.into(),
            results: Vec::new(),
            failure: Some(failure),
            latency_ms,
            skipped: None,
            timed_out: false,
            off_query: false,
            transport: Transport::default(),
        }
    }

    pub fn skipped(engine: impl Into<String>, skip: SkipReason) -> Self {
        Self {
            engine: engine.into(),
            results: Vec::new(),
            failure: None,
            latency_ms: 0,
            skipped: Some(skip),
            timed_out: false,
            off_query: false,
            transport: Transport::default(),
        }
    }

    /// An engine that answered is healthy even if it answered with nothing.
    ///
    /// This distinction is the whole point of `status: empty` versus
    /// `status: failed`: "the web had nothing" must not look like "we were
    /// blocked".
    pub fn answered(&self) -> bool {
        self.failure.is_none() && self.skipped.is_none() && !self.timed_out
    }

    /// Did this outcome contribute to the final set?
    pub fn contributed(&self, kept_urls: &std::collections::BTreeSet<String>) -> bool {
        self.results.iter().any(|r| kept_urls.contains(&r.url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_reasons_are_stable_strings() {
        // These strings reach the wire inside `engine_warnings[].code`; renaming
        // one silently changes the contract.
        assert_eq!(FailureReason::Challenge.as_str(), "challenge");
        assert_eq!(FailureReason::RateLimit.as_str(), "rate-limit");
        assert_eq!(FailureReason::Timeout.as_str(), "timeout");
        assert_eq!(FailureReason::Error.as_str(), "error");
    }

    #[test]
    fn an_empty_but_successful_outcome_counts_as_answered() {
        let o = EngineOutcome::ok("bing", Vec::new(), 5);
        assert!(o.answered(), "no results is not a failure");
    }

    #[test]
    fn a_timed_out_outcome_does_not_count_as_answered() {
        let mut o = EngineOutcome::ok("bing", Vec::new(), 5);
        o.timed_out = true;
        assert!(!o.answered());
    }

    #[test]
    fn quality_shapes_the_effective_weight() {
        let entry = EngineEntry::new(StubEngine)
            .with_weight(1.0)
            .with_quality(Quality::Low);
        assert!(entry.effective_weight() < 1.0);
    }

    #[derive(Debug)]
    struct StubEngine;
    impl Engine for StubEngine {
        fn name(&self) -> &'static str {
            "stub"
        }
        fn search<'a>(&'a self, _q: &'a EngineQuery) -> EngineFuture<'a> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }
}
