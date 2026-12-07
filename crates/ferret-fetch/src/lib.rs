//! The fetch service: ladder evaluation, and the payload a caller receives.
//!
//! One entry point, [`Fetcher::fetch`], which always returns a payload plus an
//! optional failure. That shape is deliberate: the CLI's failure *is* a payload
//! with `error` set, while MCP's failure is a stage envelope. Returning both lets
//! each surface project without re-deriving anything — see divergence D-3.

use std::time::Instant;

use ferret_config::Config;
use ferret_core::fetch::ContentCompleteness;
use ferret_core::fetch::FetchOutput;
use ferret_core::{ContentLevel, ErrorCode, FetchMethod, Stage, ToolError};
use ferret_core::{ContentReason, SettledBy};
use ferret_http::{HttpClient, HttpError};

pub mod action;
pub mod auth;
pub mod browser;
pub mod cache_tool;
pub mod crawl;
pub mod extract;
pub mod extract_modes;
pub mod extract_tool;
pub mod fetch_view;
pub mod named_schema;
pub mod page_read;
pub mod robots;
pub mod sitemap;
pub mod ssrf;
pub mod stealth;
pub mod tier;
pub mod watch;

use browser::{BrowserManager, RenderOptions};

use crate::ssrf::{
    ResolvedGuard, ServeTargetPolicy, Ssrf, SsrfRejection, guard_fetch_url, guard_resolved_target,
};
use crate::tier::{Next, Signal, Tier};

/// Result of a fetch: the payload a caller sees, plus the failure, if any.
///
/// The payload is always populated — a failed fetch still carries the URL, an empty
/// body and the status it observed. The failure is what the MCP surface renders as
/// a stage envelope.
#[derive(Debug)]
pub struct FetchOutcome {
    pub payload: FetchOutput,
    pub failure: Option<ToolError>,
    /// True when the origin answered `304 Not Modified` to a conditional request. The payload
    /// then has no body: the caller is expected to reuse its stored copy, which is what the 304
    /// is a statement about.
    pub not_modified: bool,
    /// The `ETag` the origin sent with this response, when it sent one.
    pub etag: Option<String>,
    /// The `Last-Modified` the origin sent with this response, when it sent one.
    pub last_modified: Option<String>,
    /// The page's own markup, when this rung had it.
    ///
    /// Not part of the wire payload — extraction needs it (`metadata` reads `<head>`,
    /// which markdown has none of) and nothing else does. A rung that cannot produce it
    /// (a cached row captured before this existed) leaves it `None` rather than
    /// pretending the markdown is HTML.
    pub raw_html: Option<String>,
}

impl FetchOutcome {
    pub fn is_ok(&self) -> bool {
        self.failure.is_none()
    }
}

/// Validators for a conditional revalidation.
///
/// Both are optional because an origin may send either, both or neither. Sending an empty
/// condition would be a plain request with extra headers; the fetch path omits the header
/// instead.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conditional {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

impl Conditional {
    pub fn is_empty(&self) -> bool {
        self.etag.is_none() && self.last_modified.is_none()
    }
}

#[derive(Debug, Clone, Default)]
pub struct FetchRequest {
    /// Force rendering: skips the cheap rungs.
    pub render: bool,
    /// Ignore any stored row and read the page again, then replace it.
    pub force_refresh: bool,
    /// Extra request headers.
    pub headers: Vec<(String, String)>,
    /// Browser actions to run on the rendered page, in order. Any action forces the browser rung:
    /// an HTTP response has no DOM to click.
    pub actions: Vec<ferret_core::types::fetch::BrowserAction>,
    /// Capture a full-page PNG and return it base64-encoded in the payload.
    pub screenshot: bool,
    /// Use the configured session (`FERRET_AUTH_STATE_PATH` or `FERRET_CDP_URL`).
    pub use_auth: bool,
    /// `mode=stealth`: read statically first, then escalate into a hardened browser. Unlike the
    /// other three, this does **not** force the browser rung — it changes what the browser rung is.
    pub stealth: bool,
}

impl FetchRequest {
    /// A request that must run in the browser, because it needs a DOM.
    fn needs_dom(&self) -> bool {
        self.render || self.screenshot || self.use_auth || !self.actions.is_empty()
    }

    /// Whether a stored row may answer this request.
    ///
    /// A DOM request cannot be driven from a stored body, and a stealth request is asking for a
    /// *fresh* read past whatever blocked the lower tiers — a cached wall is not that.
    fn may_serve_from_cache(&self) -> bool {
        !self.force_refresh && !self.needs_dom() && !self.stealth
    }
}

#[derive(Debug)]
pub struct Fetcher {
    http: HttpClient,
    max_content_chars: usize,
    browser: BrowserManager,
    /// Ceiling for one navigation plus the content read.
    browser_timeout: std::time::Duration,
    /// How long to let client-side rendering run before reading the DOM.
    browser_settle: std::time::Duration,
    /// The cache, when it is enabled and opened. `None` means every fetch goes to
    /// the network and nothing is stored — a working configuration, not a failure,
    /// which is why a store that will not open degrades instead of aborting.
    store: Option<ferret_store::Store>,
    /// Whether a hostname is resolved and its addresses re-checked before the socket
    /// opens. On by default: the literal guards only look at the *name*, and a public
    /// name pointing at `169.254.169.254` passes them.
    resolved_guard: bool,
    /// The private-LAN policy, shared with the literal guard so the resolved and literal
    /// decisions cannot disagree.
    allow_private: bool,
    /// Minimum gap between two requests to one origin during a crawl.
    crawl_delay: std::time::Duration,
    /// How many crawl requests may be in flight at once.
    crawl_concurrency: usize,
    /// The opt-in embedding service, when one is configured. `None` means the local vector table is
    /// never consulted or written, which is the keyless default.
    embedder: Option<ferret_embed::EmbeddingClient>,
    /// A Playwright storage-state file for `use_auth`.
    auth_state: Option<std::path::PathBuf>,
    /// A running Chrome DevTools endpoint for `use_auth`.
    cdp_url: Option<String>,
    /// When the browser rung hardens its fingerprint: never, only on an anti-bot escalation, or
    /// always.
    stealth: ferret_config::StealthMode,
    /// The timezone a hardened page claims.
    stealth_timezone: String,
}

impl Fetcher {
    pub fn new(http: HttpClient, cfg: &Config) -> Self {
        Self {
            http,
            max_content_chars: 4_000_000,
            // A store that cannot be opened is reported and ignored: refusing to
            // fetch because the disk is full would turn a cache problem into a
            // tool outage.
            store: if cfg.cache_enabled {
                match ferret_store::Store::open_with(
                    &cfg.cache_path(),
                    ferret_store::Ttl {
                        content_seconds: cfg.cache_ttl_content,
                        search_seconds: cfg.cache_ttl_search,
                    },
                ) {
                    Ok(store) => Some(store),
                    Err(e) => {
                        tracing::warn!(error = %e, "cache unavailable; fetches will not be cached");
                        None
                    }
                }
            } else {
                None
            },
            browser: BrowserManager::new(cfg),
            browser_timeout: std::time::Duration::from_millis(cfg.browser_timeout_ms),
            browser_settle: std::time::Duration::from_millis(cfg.browser_settle_ms),
            resolved_guard: cfg.fetch_resolved_guard,
            allow_private: cfg.fetch_allow_private,
            crawl_delay: std::time::Duration::from_millis(cfg.crawl_delay_ms),
            crawl_concurrency: cfg.crawl_concurrency.max(1),
            embedder: ferret_embed::EmbeddingClient::from_config(cfg),
            auth_state: cfg.auth_state_path.clone(),
            cdp_url: cfg.cdp_url.clone(),
            stealth: cfg.stealth,
            stealth_timezone: cfg.stealth_timezone.clone(),
        }
    }

    pub fn from_config(cfg: &Config) -> Result<Self, HttpError> {
        Ok(Self::new(HttpClient::new(cfg)?, cfg))
    }

    pub fn browser(&self) -> &BrowserManager {
        &self.browser
    }

    pub fn store(&self) -> Option<&ferret_store::Store> {
        self.store.as_ref()
    }

    /// The embedding service, when one is configured.
    pub fn embedder(&self) -> Option<&ferret_embed::EmbeddingClient> {
        self.embedder.as_ref()
    }

    /// The per-origin gap a crawl must leave between request starts.
    pub fn crawl_delay(&self) -> std::time::Duration {
        self.crawl_delay
    }

    /// How many crawl requests may be in flight at once. Never zero.
    pub fn crawl_concurrency(&self) -> usize {
        self.crawl_concurrency
    }

    /// Fetch one URL, escalating only on an observed signal.
    pub async fn fetch(&self, url: &str, request: &FetchRequest) -> FetchOutcome {
        self.fetch_with_conditional(url, request, None).await
    }

    /// Serve only the stored copy, stale or not, without touching the network.
    ///
    /// `mode: cache` is for a caller that wants what this install already has. A miss is a machine
    /// failure (`cache_miss`), not a page failure: the page may be perfectly reachable.
    pub fn cache_only(&self, url: &str) -> FetchOutcome {
        let started = Instant::now();
        let Some(row) = self
            .store
            .as_ref()
            .and_then(|store| store.get_content(url).ok().flatten())
        else {
            let mut payload = failed_payload(url, started.elapsed().as_millis() as u64);
            payload.error = Some("cache_miss".to_string());
            return FetchOutcome {
                payload,
                failure: Some(
                    ToolError::new(
                        ErrorCode::CacheMiss,
                        Stage::Fetch,
                        "no stored copy for this URL",
                    )
                    .with_hint("fetch it once without mode=cache to populate the store"),
                ),
                raw_html: None,
                not_modified: false,
                etag: None,
                last_modified: None,
            };
        };
        cached_outcome(row, started)
    }

    /// Fetch one URL with an optional validator, for a caller revalidating a stored copy.
    ///
    /// A `304` is a successful revalidation, not a page: the caller gets `not_modified` and no
    /// body, and is responsible for having a copy to reuse.
    pub async fn fetch_with_conditional(
        &self,
        url: &str,
        request: &FetchRequest,
        conditional: Option<&Conditional>,
    ) -> FetchOutcome {
        let started = Instant::now();

        // The cache is a rung in front of the ladder, not a tier inside it: a served
        // row never escalates, because there is nothing to escalate from. A request that needs a
        // DOM bypasses it for the same reason it bypasses HTTP: a stored body cannot be clicked,
        // screenshotted, or read through a borrowed session.
        if let Some(store) = self
            .store
            .as_ref()
            .filter(|_| request.may_serve_from_cache())
        {
            {
                match store.usable_content(url) {
                    Ok(Some(row)) => {
                        // A shell capture is a page whose frame arrived before its
                        // content. Serving it is how a reader gets a beautifully
                        // formatted page of nothing, so it is re-fetched — once, since
                        // the fresh path writes a better row over it.
                        if !row.completeness.is_shell() {
                            return cached_outcome(row, started);
                        }
                        tracing::debug!(url, "cached capture is a shell; re-fetching once");
                    }
                    Ok(None) => {}
                    Err(e) => tracing::warn!(error = %e, "cache lookup failed; reading the page"),
                }
            }
        }

        // The resolved-address check runs before the first request, not before the cache
        // lookup: a served row never dialled anything, so refusing it would be refusing a
        // page that is already on disk.
        if let Some(refusal) = self.resolved_guard_failure(url, started).await {
            return refusal;
        }

        let outcome = self.ladder(url, request, started, conditional).await;
        // A 304 is not new content: writing it would replace the stored copy with an empty
        // page, which is the opposite of what the origin just said about it.
        //
        // An authenticated read is never stored: the body may be a logged-in view, and the cache is
        // shared by every later caller of the same URL.
        if outcome.failure.is_none() && !outcome.not_modified && !request.use_auth {
            self.store_outcome(&outcome.payload, outcome.raw_html.as_deref());
        }
        outcome
    }

    /// Refuse a URL the guard rejects — by name first, then by resolved address.
    ///
    /// The literal half is the reference's `guardFetchUrl` on its `fetch` route, and it was missing
    /// here until `m9-ops-verbs`: `watch` had a guard and `fetch` did not, so `fetch
    /// http://169.254.169.254/latest/meta-data/` was attempted and only the resolved half would have
    /// caught it — and only when the address was reachable, which on a non-cloud host it is not.
    /// A guard that fires only when the target answers is not a guard.
    ///
    /// `guard_fetch_url` and `guard_serve_target` read the host as written, so
    /// `https://innocent.example/` passes them however its DNS record is pointed. This closes
    /// that case — the static-record bypass behind most instance-metadata credential theft.
    ///
    /// Two limits, named rather than implied:
    ///
    /// * **Redirect hops are not re-checked.** The reference re-runs this guard on every hop and
    ///   pins the socket to the validated address; this port follows redirects inside the HTTP
    ///   client, where there is no hook. A public URL that 302s to `http://169.254.169.254/`
    ///   is therefore not caught here yet.
    /// * **The address is not pinned**, so a record that changes between this lookup and the
    ///   connection (rebinding) is out of scope — as it is in the reference, which documents the
    ///   same gap.
    async fn resolved_guard_failure(&self, url: &str, started: Instant) -> Option<FetchOutcome> {
        let parsed = url::Url::parse(url).ok()?;

        // 1. The literal guard, always. `allow_private` is the caller's LAN opt-in; loopback is
        //    exempt by policy because a local dev server is the documented use case.
        if let Ssrf::Refused(refusal) = guard_fetch_url(url, "url", self.allow_private) {
            tracing::warn!(url, reason = %refusal.reason, "SSRF guard refused a fetch");
            return Some(refusal_outcome(url, started, &refusal));
        }

        if !self.resolved_guard {
            return None;
        }
        let host = parsed.host_str()?.to_ascii_lowercase();
        // An IP literal was already judged by the literal guard; resolving it again would be
        // asking the same question twice and could only disagree with itself.
        if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
            return None;
        }
        match guard_resolved_target(
            &host,
            "url",
            self.allow_private,
            ServeTargetPolicy {
                bind_is_loopback: true,
                allow_local_targets: false,
            },
            &crate::ssrf::SystemResolver,
        )
        .await
        {
            ResolvedGuard::Refused(refusal) => {
                tracing::warn!(url, reason = %refusal.reason, "resolved-address guard refused a fetch");
                let mut payload = failed_payload(url, started.elapsed().as_millis() as u64);
                payload.error = Some(refusal.code.as_str().to_string());
                payload.fetch_failed = Some(refusal.reason.clone());
                Some(FetchOutcome {
                    payload,
                    failure: Some(
                        ToolError::new(
                            ErrorCode::SsrfBlocked,
                            ferret_core::Stage::Fetch,
                            refusal.reason,
                        )
                        .with_hint(refusal.hint),
                    ),
                    raw_html: None,
                    not_modified: false,
                    etag: None,
                    last_modified: None,
                })
            }
            _ => None,
        }
    }

    /// Write a successful read. Failures are never written: a machine failure cached
    /// as a settled read would outlive the machine problem that caused it.
    fn store_outcome(&self, payload: &FetchOutput, raw_html: Option<&str>) {
        let Some(store) = &self.store else {
            return;
        };
        let entry = ferret_store::NewContent {
            url: payload.url.clone(),
            title: Some(payload.title.clone()),
            markdown: Some(payload.markdown.clone()),
            raw_html: raw_html.map(str::to_string),
            metadata: serde_json::to_string(&payload.metadata).ok(),
            links: serde_json::to_string(&payload.links).ok(),
            images: serde_json::to_string(&payload.images).ok(),
            fetch_method: payload
                .fetch_method
                .and_then(|m| serde_json::to_value(m).ok())
                .and_then(|v| v.as_str().map(str::to_string)),
            extractor_used: Some("readability".to_string()),
            http_status: payload.http_status,
            completeness: match &payload.content_completeness {
                Some(c) => ferret_store::Completeness {
                    level: serde_json::to_value(c.level)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string)),
                    reason: serde_json::to_value(c.reason)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string)),
                    settled_by: serde_json::to_value(c.settled_by)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string)),
                },
                None => Default::default(),
            },
        };
        if let Err(e) = store.put_content(&entry) {
            tracing::warn!(error = %e, "could not cache the fetched page");
        }
    }

    async fn ladder(
        &self,
        url: &str,
        request: &FetchRequest,
        started: Instant,
        conditional: Option<&Conditional>,
    ) -> FetchOutcome {
        let mut tier = tier::starting_tier(request.needs_dom());
        // Whether the browser rung, when reached, hardens its fingerprint. `Auto` waits for an
        // anti-bot signal: hardening a benign SPA render costs a fresh context for no benefit.
        let mut stealth = self.harden(request, false);

        loop {
            let outcome = self
                .attempt(url, tier, started, request, conditional, stealth)
                .await;

            // A rung that succeeded, or a rung that failed for a reason no higher
            // rung can cure, ends the ladder.
            if outcome.failure.is_some() {
                return outcome;
            }

            let signal = classify_signal(&outcome);
            match tier::decide(tier, &signal) {
                Next::Serve => return outcome,
                Next::Escalate(mut higher) => {
                    // An anti-bot escalation is what `auto` is for; a shell or an error status is
                    // not a bot wall, and hardening every escalation would pay for a fresh context
                    // on ordinary SPA pages.
                    stealth = self.harden(request, matches!(signal, Signal::Challenge));
                    // Walk up past rungs this build does not have. A shell that
                    // needs rendering must reach the browser, not stop at a TLS rung
                    // that is declared but unimplemented.
                    while !self.rung_is_available(higher) {
                        match higher.next() {
                            Some(next) => higher = next,
                            None => {
                                // Nothing above can serve it. Report the highest rung
                                // we tried to reach, so the hint names the real fix.
                                return self.unavailable(url, tier, higher, started);
                            }
                        }
                    }
                    tier = higher;
                }
            }
        }
    }

    async fn attempt(
        &self,
        url: &str,
        tier: Tier,
        started: Instant,
        request: &FetchRequest,
        conditional: Option<&Conditional>,
        stealth: bool,
    ) -> FetchOutcome {
        match tier {
            Tier::Http => self.http_attempt(url, started, request, conditional).await,
            Tier::Browser => self.browser_attempt(url, started, request, stealth).await,
            other => self.unavailable(url, other, other, started),
        }
    }

    /// Whether a rung can actually run right now.
    ///
    /// The browser's answer depends on whether a build is installed, which is the
    /// honest definition of "available": a declared-but-absent tier must never be
    /// entered, or the escalation reports a launch failure where the real cause is
    /// "not installed".
    fn rung_is_available(&self, tier: Tier) -> bool {
        match tier {
            Tier::Http => true,
            Tier::Tls => false,
            Tier::Browser => self.browser.resolve().is_some(),
        }
    }

    async fn browser_attempt(
        &self,
        url: &str,
        started: Instant,
        request: &FetchRequest,
        stealth: bool,
    ) -> FetchOutcome {
        let elapsed = |t: Instant| t.elapsed().as_millis() as u64;

        let Some(source) = self.browser.resolve() else {
            return FetchOutcome {
                raw_html: None,
                payload: failed_payload(url, elapsed(started)),
                failure: Some(self.browser.unavailable_error()),
                not_modified: false,
                etag: None,
                last_modified: None,
            };
        };

        let session = match self.open_session(&source, request, stealth).await {
            Ok(session) => session,
            Err(failure) => {
                return FetchOutcome {
                    raw_html: None,
                    payload: failed_payload(url, elapsed(started)),
                    failure: Some(failure),
                    not_modified: false,
                    etag: None,
                    last_modified: None,
                };
            }
        };

        tracing::debug!(
            source = %source.describe(),
            user_agent = source_user_agent(&session),
            actions = request.actions.len(),
            screenshot = request.screenshot,
            use_auth = request.use_auth,
            stealth,
            "browser session launched"
        );

        let options = RenderOptions {
            timeout: self.browser_timeout,
            settle: self.browser_settle,
            stealth,
            ..RenderOptions::default()
        };
        let page = match session
            .fetch_with_actions(url, &options, &request.actions, request.screenshot)
            .await
        {
            Ok(p) => p,
            Err(e) => {
                session.close().await;
                return FetchOutcome {
                    raw_html: None,
                    payload: failed_payload(url, elapsed(started)),
                    failure: Some(ToolError::new(
                        ErrorCode::PlaywrightFetchFailed,
                        Stage::Fetch,
                        e.to_string(),
                    )),
                    not_modified: false,
                    etag: None,
                    last_modified: None,
                };
            }
        };

        session.close().await;

        let content = page.content;
        let raw_html = content.html.clone();
        let extracted = crate::extract::extract(&raw_html, &content.final_url);
        let mut payload = FetchOutput {
            url: url.to_string(),
            title: extracted.title.clone(),
            markdown: truncate(&extracted.markdown, self.max_content_chars),
            metadata: extracted.metadata,
            links: extracted.links,
            images: extracted.images,
            fetch_method: Some(FetchMethod::Browser),
            http_status: content.status,
            response_time_ms: Some(elapsed(started)),
            content_hash: Some(extracted.content_hash),
            action_results: (!page.action_results.is_empty()).then_some(page.action_results),
            screenshot: page.screenshot,
            ..FetchOutput::default()
        };
        if !extracted.is_thin {
            payload.content_completeness = Some(ContentCompleteness::new(
                ContentLevel::Full,
                ContentReason::ContentVerified,
                SettledBy::Probe,
            ));
        }

        FetchOutcome {
            raw_html: Some(raw_html),
            payload,
            failure: None,
            not_modified: false,
            etag: None,
            last_modified: None,
        }
    }

    /// Open the browser session this request needs: the caller's, or a fresh temporary one.
    ///
    /// `use_auth` has two sources and no silent third. Neither configured is a machine failure that
    /// names both variables, because a login wall is not a property of the page.
    async fn open_session(
        &self,
        source: &crate::browser::BrowserSource,
        request: &FetchRequest,
        stealth: bool,
    ) -> Result<crate::browser::BrowserSession, ToolError> {
        if !request.use_auth {
            return self.launch_session(source, stealth).await;
        }
        if let Some(url) = self.cdp_url.as_deref().filter(|url| !url.trim().is_empty()) {
            return crate::browser::session::connect(url, crate::browser::PAGE_POOL_LIMIT)
                .await
                .map(|session| session.with_stealth_timezone(&self.stealth_timezone))
                .map_err(|error| {
                    ToolError::new(
                        ErrorCode::AuthUnavailable,
                        Stage::Fetch,
                        format!("could not attach to the Chrome at {url}: {error}"),
                    )
                    .with_hint("start Chrome with --remote-debugging-port and keep it running")
                });
        }
        let Some(path) = self.auth_state.as_deref() else {
            return Err(ToolError::new(
                ErrorCode::AuthUnavailable,
                Stage::Fetch,
                "use_auth was requested but no session is configured",
            )
            .with_hint(
                "set FERRET_AUTH_STATE_PATH to a Playwright storage-state JSON file, or \
                 FERRET_CDP_URL to a running Chrome",
            ));
        };
        let state = crate::auth::read_state(path).map_err(|error| {
            ToolError::new(ErrorCode::AuthUnavailable, Stage::Fetch, error).with_hint(
                "the file is Playwright's storage-state JSON: {cookies:[…], origins:[…]}",
            )
        })?;
        let session = self.launch_session(source, stealth).await?;
        if let Err(error) = session.apply_auth_state(&state).await {
            session.close().await;
            return Err(ToolError::new(
                ErrorCode::AuthUnavailable,
                Stage::Fetch,
                error,
            ));
        }
        Ok(session)
    }

    /// Whether the browser rung hardens its fingerprint for this request.
    ///
    /// `mode=stealth` and `stealth=on` always do; `auto` only when the lower tiers hit a challenge;
    /// `off` never.
    fn harden(&self, request: &FetchRequest, anti_bot_escalation: bool) -> bool {
        request.stealth
            || self.stealth == ferret_config::StealthMode::On
            || (self.stealth == ferret_config::StealthMode::Auto && anti_bot_escalation)
    }

    /// Launch a session, hardened or not.
    async fn launch_session(
        &self,
        source: &crate::browser::BrowserSource,
        stealth: bool,
    ) -> Result<crate::browser::BrowserSession, ToolError> {
        if stealth {
            crate::browser::session::launch_stealth(source, &self.stealth_timezone)
                .await
                .map_err(|error| ToolError::new(ErrorCode::BrowserUnavailable, Stage::Fetch, error))
        } else {
            self.browser.launch(source).await
        }
    }

    async fn http_attempt(
        &self,
        url: &str,
        started: Instant,
        request: &FetchRequest,
        conditional: Option<&Conditional>,
    ) -> FetchOutcome {
        let mut headers: Vec<(&str, &str)> = Vec::new();
        if let Some(conditional) = conditional {
            if let Some(etag) = conditional.etag.as_deref() {
                headers.push(("If-None-Match", etag));
            }
            if let Some(last_modified) = conditional.last_modified.as_deref() {
                headers.push(("If-Modified-Since", last_modified));
            }
        }
        let owned: Vec<(String, String)> = request.headers.clone();
        for (k, v) in &owned {
            headers.push((k.as_str(), v.as_str()));
        }
        headers.push((
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        ));

        let elapsed = |t: Instant| t.elapsed().as_millis() as u64;

        match self.http.get(url, &headers).await {
            Err(err) => {
                let code = match &err {
                    HttpError::Timeout { .. } => ErrorCode::Timeout,
                    _ => ErrorCode::FetchFailed,
                };
                let stage = Stage::Fetch;
                FetchOutcome {
                    payload: failed_payload(url, elapsed(started)),
                    failure: Some(ToolError::new(code, stage, err.to_string())),
                    raw_html: None,
                    not_modified: false,
                    etag: None,
                    last_modified: None,
                }
            }
            Ok(response) => {
                let content_type = response.content_type.clone();
                let is_html = content_type
                    .as_deref()
                    .map(|ct| ct.contains("html") || ct.contains("xml"))
                    .unwrap_or_else(|| response.text().trim_start().starts_with('<'));

                let body_text = response.text();
                let mut payload = FetchOutput {
                    // The URL after redirects: the reference reports where the page
                    // actually came from, and `https://example.com` and
                    // `https://example.com/` are the same page written twice.
                    url: response.final_url.clone(),
                    fetch_method: Some(FetchMethod::Http),
                    http_status: Some(response.status),
                    response_time_ms: Some(elapsed(started)),
                    ..FetchOutput::default()
                };

                let etag = response.header("etag").map(str::to_string);
                let last_modified = response.header("last-modified").map(str::to_string);

                // A 304 is an answer about stored bytes, not a page. Returning an empty body
                // with `not_modified` is the only honest shape: the caller reuses its copy.
                if response.status == 304 {
                    payload.markdown.clear();
                    return FetchOutcome {
                        payload,
                        failure: None,
                        raw_html: None,
                        not_modified: true,
                        etag,
                        last_modified,
                    };
                }

                if response.status >= 400 {
                    // A page failure: the origin answered, and the answer was an
                    // error. Escalation may still help a 403, so the tier decision
                    // gets a chance before this is finalised.
                    payload.error = Some(format!("Upstream returned HTTP {}", response.status));
                    payload.title = String::new();
                    payload.markdown = String::new();
                    let failure = if response.status == 403 || response.status == 429 {
                        ToolError::new(
                            ErrorCode::HttpStatus,
                            Stage::Fetch,
                            format!("Upstream returned HTTP {}", response.status),
                        )
                        .with_hint(
                            "A different transport may be accepted; the TLS and browser tiers are not implemented yet",
                        )
                    } else {
                        ToolError::new(
                            ErrorCode::HttpStatus,
                            Stage::Fetch,
                            format!("Upstream returned HTTP {}", response.status),
                        )
                    };
                    return FetchOutcome {
                        payload,
                        failure: Some(failure),
                        raw_html: Some(body_text),
                        not_modified: false,
                        etag,
                        last_modified,
                    };
                }

                // A PDF is a page whose bytes are not HTML. Extract its text rather than
                // serving mojibake; a document the extractor cannot read falls back to the
                // byte-serving path below.
                let declared_pdf = content_type.as_deref().is_some_and(|ct| ct.contains("pdf"));
                if declared_pdf || response.body.starts_with(b"%PDF") {
                    match pdf_extract::extract_text_from_mem(&response.body) {
                        Ok(text) if !text.trim().is_empty() => {
                            payload.markdown = truncate(&text, self.max_content_chars);
                            payload.content_hash = Some(sha256_hex(payload.markdown.as_bytes()));
                            payload.title = String::new();
                            return FetchOutcome {
                                payload,
                                failure: None,
                                raw_html: Some(body_text),
                                not_modified: false,
                                etag,
                                last_modified,
                            };
                        }
                        Ok(_) => {
                            tracing::debug!(url, "pdf had no extractable text; serving bytes");
                        }
                        Err(error) => {
                            tracing::debug!(url, %error, "pdf text extraction failed; serving bytes");
                        }
                    }
                }

                if !is_html {
                    // Plain text is already served: the byte tier is the HTTP rung.
                    payload.markdown = truncate(&body_text, self.max_content_chars);
                    payload.content_hash = Some(sha256_hex(payload.markdown.as_bytes()));
                    payload.title = String::new();
                    return FetchOutcome {
                        payload,
                        failure: None,
                        raw_html: Some(body_text),
                        not_modified: false,
                        etag,
                        last_modified,
                    };
                }

                let extracted = extract::extract(&body_text, &response.final_url);
                payload.title = extracted.title.clone();
                payload.markdown = truncate(&extracted.markdown, self.max_content_chars);
                payload.metadata = extracted.metadata;
                payload.links = extracted.links;
                payload.images = extracted.images;
                payload.content_hash = Some(extracted.content_hash);
                if extracted.is_thin {
                    // The contract already has the vocabulary for this: a partial
                    // body whose thinness was settled by a probe. Using it means the
                    // signal is on the wire, not hidden in a local heuristic.
                    payload.content_completeness = Some(ContentCompleteness::new(
                        ContentLevel::Partial,
                        ContentReason::ThinContent,
                        SettledBy::Probe,
                    ));
                }

                FetchOutcome {
                    payload,
                    failure: None,
                    raw_html: Some(body_text),
                    not_modified: false,
                    etag,
                    last_modified,
                }
            }
        }
    }

    /// The rung exists in the vocabulary but not in this build.
    ///
    /// This is the machine-failure path from divergence D-2: the page is not
    /// broken, the host is missing a component, and the hint names the fix.
    fn unavailable(&self, url: &str, at: Tier, wanted: Tier, started: Instant) -> FetchOutcome {
        let (code, hint) = match wanted {
            Tier::Tls => (
                ErrorCode::TlsTierUnavailable,
                "the TLS-impersonation tier is not built into this version",
            ),
            Tier::Browser => (
                ErrorCode::BrowserUnavailable,
                "install a browser engine to render JavaScript pages",
            ),
            Tier::Http => (
                ErrorCode::FetchFailed,
                "the HTTP tier could not serve this page",
            ),
        };
        let payload = failed_payload(url, started.elapsed().as_millis() as u64);
        FetchOutcome {
            raw_html: None,
            payload,
            failure: Some(
                ToolError::new(
                    code,
                    Stage::Fetch,
                    format!(
                        "{} tier is unavailable; the page needed `{}`",
                        wanted.name(),
                        at.name()
                    ),
                )
                .with_hint(hint),
            ),
            not_modified: false,
            etag: None,
            last_modified: None,
        }
    }
}

/// Which rung could serve a requested tier, in this build.
fn source_user_agent(session: &browser::BrowserSession) -> &str {
    session.user_agent.as_deref().unwrap_or("<unknown>")
}

/// Classify what a successful-looking attempt actually observed.
fn classify_signal(outcome: &FetchOutcome) -> Signal {
    if let Some(failure) = &outcome.failure {
        return match failure.code {
            ErrorCode::HttpStatus => Signal::ErrorStatus(outcome.payload.http_status.unwrap_or(0)),
            ErrorCode::BlockedByChallenge => Signal::Challenge,
            _ => Signal::Ordinary,
        };
    }
    // Thinness is decided during extraction, from the DOM, and carried on the
    // payload. Re-deriving it here from markdown length would flag a legitimate
    // link directory as a shell.
    match &outcome.payload.content_completeness {
        Some(c) if c.level == ContentLevel::Partial => Signal::Shell,
        _ => Signal::Ordinary,
    }
}

/// A refusal, as the payload the fetch surface renders.
///
/// The machine code goes in `error` (a caller keys on it) and the sentence in `fetch_failed`, which
/// is the field the reference sets for an upstream failure. The `ToolError` is what the MCP surface
/// turns into a stage envelope.
fn refusal_outcome(url: &str, started: Instant, refusal: &SsrfRejection) -> FetchOutcome {
    let mut payload = failed_payload(url, started.elapsed().as_millis() as u64);
    payload.error = Some(refusal.code.as_str().to_string());
    payload.fetch_failed = Some(refusal.reason.clone());
    FetchOutcome {
        payload,
        failure: Some(
            ToolError::new(
                ErrorCode::SsrfBlocked,
                ferret_core::Stage::Fetch,
                refusal.reason.clone(),
            )
            .with_hint(refusal.hint.clone()),
        ),
        raw_html: None,
        not_modified: false,
        etag: None,
        last_modified: None,
    }
}

fn failed_payload(url: &str, elapsed_ms: u64) -> FetchOutput {
    FetchOutput {
        url: url.to_string(),
        cached: false,
        response_time_ms: Some(elapsed_ms),
        solve_method: ferret_core::TriState::Absent,
        ..FetchOutput::default()
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    s.chars().take(max_chars).collect()
}

/// Turn a stored row back into the wire shape a fetch would have produced.
///
/// Every field a cached response carries is taken from the row; nothing is invented.
/// `content_completeness` travels because a served capture that only had a page's frame
/// still only has its frame, and the caller is entitled to know that.
pub(crate) fn cached_outcome(row: ferret_store::CachedContent, started: Instant) -> FetchOutcome {
    let raw_html = row.raw_html.clone();
    let metadata: ferret_core::fetch::PageMetadata = row
        .metadata
        .as_deref()
        .and_then(|m| serde_json::from_str(m).ok())
        .unwrap_or_default();
    let links: Vec<String> = row
        .links
        .as_deref()
        .and_then(|l| serde_json::from_str(l).ok())
        .unwrap_or_default();
    let images: Vec<String> = row
        .images
        .as_deref()
        .and_then(|i| serde_json::from_str(i).ok())
        .unwrap_or_default();
    let completeness = match (
        &row.completeness.level,
        &row.completeness.reason,
        &row.completeness.settled_by,
    ) {
        (Some(level), Some(reason), Some(settled)) => {
            let level: Option<ContentLevel> =
                serde_json::from_value(serde_json::Value::String(level.clone())).ok();
            let reason: Option<ContentReason> =
                serde_json::from_value(serde_json::Value::String(reason.clone())).ok();
            let settled: Option<SettledBy> =
                serde_json::from_value(serde_json::Value::String(settled.clone())).ok();
            match (level, reason, settled) {
                (Some(l), Some(r), Some(s)) => Some(ContentCompleteness::new(l, r, s)),
                _ => None,
            }
        }
        _ => None,
    };

    FetchOutcome {
        raw_html,
        payload: FetchOutput {
            url: row.url,
            title: row.title.unwrap_or_default(),
            markdown: row.markdown.unwrap_or_default(),
            metadata,
            links,
            images,
            cached: true,
            cached_at: Some(row.fetched_at),
            fetch_method: Some(FetchMethod::Cache),
            http_status: row.http_status,
            content_hash: row.content_hash,
            content_completeness: completeness,
            response_time_ms: Some(started.elapsed().as_millis() as u64),
            ..FetchOutput::default()
        },
        failure: None,
        not_modified: false,
        etag: None,
        last_modified: None,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome_with(markdown: &str, title: &str) -> FetchOutcome {
        FetchOutcome {
            raw_html: None,
            payload: FetchOutput {
                markdown: markdown.to_string(),
                title: title.to_string(),
                ..FetchOutput::default()
            },
            failure: None,
            not_modified: false,
            etag: None,
            last_modified: None,
        }
    }

    /// A request that needs a DOM never starts at HTTP: there is nothing to click in a byte stream,
    /// and a stored body is not a page a caller can drive.
    #[test]
    fn a_dom_request_skips_the_cheap_rungs() {
        assert!(!FetchRequest::default().needs_dom());
        for request in [
            FetchRequest {
                render: true,
                ..FetchRequest::default()
            },
            FetchRequest {
                screenshot: true,
                ..FetchRequest::default()
            },
            FetchRequest {
                use_auth: true,
                ..FetchRequest::default()
            },
            FetchRequest {
                actions: vec![ferret_core::types::fetch::BrowserAction::Wait { ms: 1 }],
                ..FetchRequest::default()
            },
        ] {
            assert!(request.needs_dom(), "{request:?}");
            assert_eq!(tier::starting_tier(request.needs_dom()), Tier::Browser);
            assert!(!request.may_serve_from_cache(), "{request:?}");
        }
    }

    /// Stealth starts at HTTP — it is what the *browser* rung becomes — but it never serves a stored
    /// copy: the caller is asking for a fresh read past a wall.
    #[test]
    fn a_stealth_request_starts_cheap_and_skips_the_cache() {
        let request = FetchRequest {
            stealth: true,
            ..FetchRequest::default()
        };
        assert!(!request.needs_dom());
        assert_eq!(tier::starting_tier(request.needs_dom()), Tier::Http);
        assert!(!request.may_serve_from_cache());
        assert!(FetchRequest::default().may_serve_from_cache());
    }

    fn stealth_config(mode: ferret_config::StealthMode) -> Config {
        Config {
            stealth: mode,
            ..Config::default()
        }
    }

    /// The three-mode matrix, pinned: `off` never, `auto` only on a challenge, `on` always.
    #[test]
    fn hardening_follows_the_configured_mode() {
        let plain = FetchRequest::default();
        let forced = FetchRequest {
            stealth: true,
            ..FetchRequest::default()
        };
        let fetcher = |mode| {
            Fetcher::new(
                HttpClient::new(&stealth_config(mode)).expect("client"),
                &stealth_config(mode),
            )
        };

        let off = fetcher(ferret_config::StealthMode::Off);
        assert!(!off.harden(&plain, false));
        assert!(!off.harden(&plain, true), "off means off");
        assert!(off.harden(&forced, false), "mode=stealth is explicit");

        let auto = fetcher(ferret_config::StealthMode::Auto);
        assert!(!auto.harden(&plain, false));
        assert!(auto.harden(&plain, true));
        assert!(auto.harden(&forced, false));

        let on = fetcher(ferret_config::StealthMode::On);
        assert!(on.harden(&plain, false));
        assert!(on.harden(&plain, true));
    }

    #[test]
    fn a_body_with_prose_is_ordinary() {
        let o = outcome_with(
            "A real article with several sentences. It continues here. And here too, at length.",
            "Title",
        );
        assert_eq!(classify_signal(&o), Signal::Ordinary);
    }

    #[test]
    fn an_unmarked_empty_body_is_ordinary() {
        // No probe ran, so nothing claims thinness. A caller gets an empty body and
        // a successful fetch, which is the honest answer.
        assert_eq!(classify_signal(&outcome_with("", "")), Signal::Ordinary);
    }

    #[test]
    fn a_thin_payload_is_a_shell_signal() {
        let mut o = outcome_with("", "App");
        o.payload.content_completeness = Some(ContentCompleteness::new(
            ContentLevel::Partial,
            ContentReason::ThinContent,
            SettledBy::Probe,
        ));
        assert_eq!(classify_signal(&o), Signal::Shell);
    }

    #[test]
    fn a_full_payload_is_ordinary_even_with_lots_of_links() {
        let mut o = outcome_with("[a](https://x.example/1)", "Index");
        o.payload.content_completeness = Some(ContentCompleteness::new(
            ContentLevel::Full,
            ContentReason::ContentVerified,
            SettledBy::Probe,
        ));
        assert_eq!(classify_signal(&o), Signal::Ordinary);
    }

    #[test]
    fn a_challenge_failure_is_a_challenge_signal() {
        let mut o = outcome_with("", "");
        o.failure = Some(ToolError::new(
            ErrorCode::BlockedByChallenge,
            Stage::Fetch,
            "captcha",
        ));
        assert_eq!(classify_signal(&o), Signal::Challenge);
    }

    #[test]
    fn an_error_status_carries_the_status() {
        let mut o = outcome_with("", "");
        o.payload.http_status = Some(403);
        o.failure = Some(ToolError::new(ErrorCode::HttpStatus, Stage::Fetch, "403"));
        assert_eq!(classify_signal(&o), Signal::ErrorStatus(403));
    }

    #[test]
    fn a_failed_payload_still_carries_the_url() {
        let p = failed_payload("https://example.com/x", 12);
        assert_eq!(p.url, "https://example.com/x");
        assert!(!p.cached);
        assert_eq!(p.response_time_ms, Some(12));
    }

    #[test]
    fn truncation_is_char_not_byte_safe() {
        assert_eq!(truncate("日本語テスト", 3), "日本語");
    }
}
