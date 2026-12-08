pub mod edit;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Every knob the port reads. Field names map to `FERRET_<UPPER_SNAKE>`.
///
/// Unknown keys in a config file are an error: a typo that silently does nothing
/// is worse than a startup failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsTier {
    /// The rung does not exist for this install; a challenge escalates straight to the browser.
    #[default]
    Off,
    /// Try plain HTTP first, then the impersonating client when the origin blocks or the
    /// connection fails.
    Auto,
    /// Start every page read at the impersonating client.
    On,
}

impl TlsTier {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "" => Some(Self::Off),
            "auto" => Some(Self::Auto),
            "on" => Some(Self::On),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Auto => "auto",
            Self::On => "on",
        }
    }
}

/// When the browser rung hardens its fingerprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StealthMode {
    /// Never harden: the browser is the managed build with its quiet flags only.
    Off,
    /// Harden only when a lower tier was blocked by a challenge. The default: a benign render does
    /// not pay for a fresh hardened context.
    #[default]
    Auto,
    /// Harden every browser fetch, including a caller-forced `render_js`.
    On,
}

impl StealthMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "auto" | "" => Some(Self::Auto),
            "on" => Some(Self::On),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Auto => "auto",
            Self::On => "on",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// Where the port keeps its state. `~` is expanded.
    pub data_dir: PathBuf,
    /// Where `clone` writes mirrors and a bare-host `pack` looks for one.
    pub mirror_dir: PathBuf,
    /// Reserved directory inside a mirror. It holds crawl state and localised assets.
    pub clone_reserved: String,
    /// Concurrent page render sources for `clone`.
    pub clone_page_workers: usize,
    /// Concurrent asset downloads for `clone`.
    pub clone_asset_workers: usize,
    /// Per-asset byte cap for `clone`.
    pub clone_max_asset_bytes: u64,
    /// Optional reranking service base URL (Cohere-style `POST <base>/rerank`). Unset means no
    /// reranking: fusion order is the answer, which is the keyless default.
    pub rerank_api_base: Option<String>,
    /// Bearer token for the reranking service.
    pub rerank_api_key: Option<String>,
    /// Model name sent to the reranking service.
    pub rerank_model: String,
    /// Drop results whose rerank score is below this. `0` keeps all, which is the default.
    pub relevance_threshold: f64,
    /// Optional OpenAI-compatible embedding service base URL (`POST <base>/embeddings`). Unset
    /// means no embeddings: `find_similar` reports `embedding_available: false`, `cache
    /// mode=hybrid` falls through to full-text, and no vector table is written.
    pub embed_api_base: Option<String>,
    /// Bearer token for the embedding service.
    pub embed_api_key: Option<String>,
    /// Model name sent to the embedding service.
    pub embed_model: String,
    /// The width every stored vector must have. Fixed per install: a table cannot mix widths,
    /// and a query vector of the wrong width is a configuration error, not a short comparison.
    pub embed_dimensions: usize,
    /// Whether a search re-scores its fused list by semantic closeness to the query. Off by
    /// default: it costs one embedding per result, and a keyword install must not pay for it.
    pub context_rank: bool,
    /// A Playwright-style storage-state JSON file: cookies and localStorage for `use_auth`.
    /// Unset means `use_auth` has no session to borrow unless `cdp_url` is set.
    pub auth_state_path: Option<PathBuf>,
    /// A running Chrome DevTools endpoint to attach to for `use_auth` (`ws://…` or
    /// `http://host:port`). Attaching borrows the human's live session without copying it.
    pub cdp_url: Option<String>,
    /// Whether a `use_auth` fetch writes its cookies and local storage back to `auth_state_path`.
    /// Off by default: silently rewriting a credentials file is a surprise, so it is opt-in.
    pub auth_write_back: bool,
    /// When the browser rung hardens its fingerprint. `auto` (the default) hardens only an
    /// anti-bot escalation; `mode=stealth` on a request forces it regardless.
    pub stealth: StealthMode,
    /// The timezone a hardened page claims.
    pub stealth_timezone: String,
    /// Whether the fetch ladder may use the TLS/JA3/JA4 impersonating client, and when.
    pub fetch_tls: TlsTier,
    /// Browser profile the TLS rung presents. `None` uses the built-in pin.
    pub fetch_tls_profile: Option<String>,
    /// Platform the TLS rung claims. `None` matches the host.
    pub fetch_tls_platform: Option<String>,
    /// Whether per-domain routing is remembered in `domain_routing` and consulted before a fetch.
    /// On by default: it is how a domain that needed the browser avoids paying for two failed rungs
    /// on every visit. An observation expires after a week.
    pub learn_routing: bool,
    /// Successful impersonations before a domain is tried TLS-first.
    pub tls_success_threshold: i64,
    /// Outbound proxy for page traffic (`http://host:port`, optionally `user:pass@`). Used by the
    /// HTTP ladder, the TLS rung and the browser launch.
    pub proxy_url: Option<String>,
    /// Whether the configured proxy is used. `false` keeps the URL but goes direct.
    pub use_proxy: bool,
    /// Hosts that bypass the proxy. Loopback is always included.
    pub no_proxy: Vec<String>,
    /// Minimum gap between two requests to one origin during a `crawl`, in milliseconds.
    /// A `Crawl-delay` in `robots.txt` overrides this upward; it never lowers it.
    pub crawl_delay_ms: u64,
    /// How many pages a `crawl` may have in flight at once. Kept small because the crawl
    /// is same-origin and polite, not a bulk harvester.
    pub crawl_concurrency: usize,
    /// Hard cap on a single response body.
    pub max_response_bytes: usize,
    /// Per-engine abort budget.
    pub engine_timeout_ms: u64,
    /// Pool soft deadline: engines still in flight past this are recorded and
    /// abandoned, but their requests keep running.
    pub pool_soft_deadline_ms: u64,
    /// Tighter budget for engines the breaker has repeatedly tripped.
    pub chronic_deadline_ms: u64,
    /// Base rest applied after an engine failure; escalates on repeats.
    pub rest_base_ms: u64,
    /// Timeout for one HTTP request in the fetch ladder.
    pub http_timeout_ms: u64,
    /// Advertised user agent.
    pub user_agent: String,
    /// Optional engine allowlist / ordering, e.g. `bing,duckduckgo`.
    pub engines: Option<Vec<String>>,
    /// `tracing` env filter.
    pub log: String,
    /// The Chrome for Testing version `ferret browser install` fetches when none
    /// is named. `None` means "use the built-in pin", which is what keeps two
    /// machines on the same build.
    pub browser_version: Option<String>,
    /// Browser profile the engine lane presents. `None` uses the built-in pin.
    /// A closed set — see `ferret_tls::BrowserProfile`.
    pub engine_profile: Option<String>,
    /// Platform the engine lane claims. `None` means "match the host", which keeps
    /// the header set coherent with the transport underneath it.
    pub engine_platform: Option<String>,
    /// Brave Search API subscription key. An engine that needs it is absent until it is
    /// set, which is how the reference builds its pools: a keyless install has no Brave.
    pub brave_api_key: Option<String>,
    /// GitHub token, for the code-search engine. Same rule: absent until configured.
    pub github_token: Option<String>,
    /// Marginalia's own key. The public one is shared and rate-limited, so this is an
    /// upgrade rather than a requirement — the engine works without it, badly.
    pub marginalia_api_key: Option<String>,
    /// Whether the cache is consulted and written. On by default: a cache that has to
    /// be switched on is a cache nobody has.
    pub cache_enabled: bool,
    /// Where `ferret serve` binds and where `ferret health` looks for it. Loopback by default:
    /// a daemon that answers anyone on the network is a decision, not a default.
    pub daemon_host: String,
    pub daemon_port: u16,
    /// Whether a fetch resolves its hostname and re-checks every returned address before
    /// connecting. On by default: the literal guard only reads the name, so a public name whose
    /// record points at `169.254.169.254` (or 10/8, or loopback) passed it. Set
    /// `FERRET_FETCH_RESOLVED_GUARD=0` to skip the extra lookup — which reopens that bypass, so
    /// the setting is for diagnosis, not for production.
    pub fetch_resolved_guard: bool,
    /// Whether a private LAN address may be fetched. Off by default, so a home device is a
    /// deliberate opt-in; loopback and `localhost` are always allowed because the docs promise
    /// that a local dev server works. Cloud-metadata addresses are blocked in every mode.
    ///
    /// Named in `ferret_fetch::ssrf`'s refusal hint long before it existed here — the hint told
    /// callers to set `FERRET_FETCH_ALLOW_PRIVATE` and nothing read it. `agent` is the first
    /// caller that needs to pass the policy through, so this is where it became real.
    pub fetch_allow_private: bool,
    /// How long a stored answer set is believed, in seconds. The reference's default.
    pub cache_ttl_search: u64,
    /// How long a stored page is believed, in seconds. The reference's default.
    pub cache_ttl_content: u64,
    /// Ceiling for one browser navigation plus the content read.
    pub browser_timeout_ms: u64,
    /// **Ceiling** on waiting for the DOM to stop changing, not a fixed sleep.
    /// The session polls the document's text length and stops when it stabilises,
    /// so a static page costs a few hundred milliseconds and a slow renderer gets
    /// the full budget.
    pub browser_settle_ms: u64,
}

/// A layer of the resolution: every field optional, unknown keys rejected.
///
/// `deny_unknown_fields` is what turns a typo in a config file into a startup
/// error instead of a silently ignored line.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct PartialConfig {
    data_dir: Option<PathBuf>,
    mirror_dir: Option<PathBuf>,
    clone_reserved: Option<String>,
    clone_page_workers: Option<usize>,
    clone_asset_workers: Option<usize>,
    clone_max_asset_bytes: Option<u64>,
    rerank_api_base: Option<String>,
    rerank_api_key: Option<String>,
    rerank_model: Option<String>,
    relevance_threshold: Option<f64>,
    embed_api_base: Option<String>,
    embed_api_key: Option<String>,
    embed_model: Option<String>,
    embed_dimensions: Option<usize>,
    context_rank: Option<bool>,
    auth_state_path: Option<PathBuf>,
    cdp_url: Option<String>,
    auth_write_back: Option<bool>,
    stealth: Option<StealthMode>,
    stealth_timezone: Option<String>,
    fetch_tls: Option<TlsTier>,
    fetch_tls_profile: Option<String>,
    fetch_tls_platform: Option<String>,
    learn_routing: Option<bool>,
    tls_success_threshold: Option<i64>,
    proxy_url: Option<String>,
    use_proxy: Option<bool>,
    no_proxy: Option<Vec<String>>,
    crawl_delay_ms: Option<u64>,
    crawl_concurrency: Option<usize>,
    max_response_bytes: Option<usize>,
    engine_timeout_ms: Option<u64>,
    pool_soft_deadline_ms: Option<u64>,
    chronic_deadline_ms: Option<u64>,
    rest_base_ms: Option<u64>,
    http_timeout_ms: Option<u64>,
    user_agent: Option<String>,
    engines: Option<Vec<String>>,
    log: Option<String>,
    browser_version: Option<String>,
    browser_timeout_ms: Option<u64>,
    browser_settle_ms: Option<u64>,
    engine_profile: Option<String>,
    engine_platform: Option<String>,
    brave_api_key: Option<String>,
    github_token: Option<String>,
    marginalia_api_key: Option<String>,
    cache_enabled: Option<bool>,
    fetch_allow_private: Option<bool>,
    daemon_host: Option<String>,
    daemon_port: Option<u16>,
    fetch_resolved_guard: Option<bool>,
    cache_ttl_search: Option<u64>,
    cache_ttl_content: Option<u64>,
}

impl PartialConfig {
    /// Overlay `self` on `base`: a set field wins, an unset field leaves `base`
    /// alone. This is the entire precedence rule, in one function.
    fn overlay(self, base: &mut Config) {
        if let Some(v) = self.data_dir {
            base.data_dir = v;
        }
        if let Some(v) = self.mirror_dir {
            base.mirror_dir = v;
        }
        if let Some(v) = self.clone_reserved {
            base.clone_reserved = v;
        }
        if let Some(v) = self.clone_page_workers {
            base.clone_page_workers = v;
        }
        if let Some(v) = self.clone_asset_workers {
            base.clone_asset_workers = v;
        }
        if let Some(v) = self.clone_max_asset_bytes {
            base.clone_max_asset_bytes = v;
        }
        if let Some(v) = self.rerank_api_base {
            base.rerank_api_base = Some(v);
        }
        if let Some(v) = self.rerank_api_key {
            base.rerank_api_key = Some(v);
        }
        if let Some(v) = self.rerank_model {
            base.rerank_model = v;
        }
        if let Some(v) = self.relevance_threshold {
            base.relevance_threshold = v;
        }
        if let Some(v) = self.embed_api_base {
            base.embed_api_base = Some(v);
        }
        if let Some(v) = self.embed_api_key {
            base.embed_api_key = Some(v);
        }
        if let Some(v) = self.embed_model {
            base.embed_model = v;
        }
        if let Some(v) = self.embed_dimensions {
            base.embed_dimensions = v;
        }
        if let Some(v) = self.context_rank {
            base.context_rank = v;
        }
        if let Some(v) = self.auth_state_path {
            base.auth_state_path = Some(v);
        }
        if let Some(v) = self.cdp_url {
            base.cdp_url = Some(v);
        }
        if let Some(v) = self.auth_write_back {
            base.auth_write_back = v;
        }
        if let Some(v) = self.stealth {
            base.stealth = v;
        }
        if let Some(v) = self.stealth_timezone {
            base.stealth_timezone = v;
        }
        if let Some(v) = self.fetch_tls {
            base.fetch_tls = v;
        }
        if let Some(v) = self.fetch_tls_profile {
            base.fetch_tls_profile = Some(v);
        }
        if let Some(v) = self.fetch_tls_platform {
            base.fetch_tls_platform = Some(v);
        }
        if let Some(v) = self.learn_routing {
            base.learn_routing = v;
        }
        if let Some(v) = self.tls_success_threshold {
            base.tls_success_threshold = v;
        }
        if let Some(v) = self.proxy_url {
            base.proxy_url = Some(v);
        }
        if let Some(v) = self.use_proxy {
            base.use_proxy = v;
        }
        if let Some(v) = self.no_proxy {
            base.no_proxy = v;
        }
        if let Some(v) = self.crawl_delay_ms {
            base.crawl_delay_ms = v;
        }
        if let Some(v) = self.crawl_concurrency {
            base.crawl_concurrency = v;
        }
        if let Some(v) = self.max_response_bytes {
            base.max_response_bytes = v;
        }
        if let Some(v) = self.engine_timeout_ms {
            base.engine_timeout_ms = v;
        }
        if let Some(v) = self.pool_soft_deadline_ms {
            base.pool_soft_deadline_ms = v;
        }
        if let Some(v) = self.chronic_deadline_ms {
            base.chronic_deadline_ms = v;
        }
        if let Some(v) = self.rest_base_ms {
            base.rest_base_ms = v;
        }
        if let Some(v) = self.http_timeout_ms {
            base.http_timeout_ms = v;
        }
        if let Some(v) = self.user_agent {
            base.user_agent = v;
        }
        if let Some(v) = self.engines {
            base.engines = Some(v);
        }
        if let Some(v) = self.log {
            base.log = v;
        }
        if let Some(v) = self.browser_version {
            base.browser_version = Some(v);
        }
        if let Some(v) = self.browser_timeout_ms {
            base.browser_timeout_ms = v;
        }
        if let Some(v) = self.browser_settle_ms {
            base.browser_settle_ms = v;
        }
        if let Some(v) = self.engine_profile {
            base.engine_profile = Some(v);
        }
        if let Some(v) = self.engine_platform {
            base.engine_platform = Some(v);
        }
        if let Some(v) = self.brave_api_key {
            base.brave_api_key = Some(v);
        }
        if let Some(v) = self.github_token {
            base.github_token = Some(v);
        }
        if let Some(v) = self.marginalia_api_key {
            base.marginalia_api_key = Some(v);
        }
        if let Some(v) = self.cache_enabled {
            base.cache_enabled = v;
        }
        if let Some(v) = self.fetch_allow_private {
            base.fetch_allow_private = v;
        }
        if let Some(v) = self.daemon_host {
            base.daemon_host = v;
        }
        if let Some(v) = self.daemon_port {
            base.daemon_port = v;
        }
        if let Some(v) = self.fetch_resolved_guard {
            base.fetch_resolved_guard = v;
        }
        if let Some(v) = self.cache_ttl_search {
            base.cache_ttl_search = v;
        }
        if let Some(v) = self.cache_ttl_content {
            base.cache_ttl_content = v;
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        let data_dir = default_data_dir();
        Self {
            mirror_dir: data_dir.join("mirrors"),
            data_dir,
            max_response_bytes: 20 * 1024 * 1024,
            engine_timeout_ms: 10_000,
            pool_soft_deadline_ms: 3_500,
            chronic_deadline_ms: 1_200,
            rest_base_ms: 30_000,
            http_timeout_ms: 15_000,
            // Product token plus a contact URL, which is what Wikimedia's edge
            // enforces: a user agent without one is refused with HTTP 403. Measured
            // — `ferret/0.1.0 (webferret)` and `curl/8.5.0` both got 403 while the
            // same request with a URL got 200. The answer to a UA policy is a
            // compliant UA, not a spoofed one.
            user_agent: format!(
                "webferret/{} (+https://github.com/zeaphoo/webferret)",
                env!("CARGO_PKG_VERSION")
            ),
            engines: None,
            log: "info".to_string(),
            browser_version: None,
            browser_timeout_ms: 20_000,
            browser_settle_ms: 8_000,
            engine_profile: None,
            engine_platform: None,
            brave_api_key: None,
            github_token: None,
            marginalia_api_key: None,
            cache_enabled: true,
            fetch_allow_private: false,
            daemon_host: "127.0.0.1".to_string(),
            daemon_port: 3333,
            fetch_resolved_guard: true,
            // The reference's `cacheTtlSearch` / `cacheTtlContent`: a day for a set of
            // answers, a week for a page. A page changes when its author changes it; a
            // set of results changes when the web notices.
            cache_ttl_search: 86_400,
            cache_ttl_content: 604_800,
            clone_reserved: "_ferret".to_string(),
            clone_page_workers: 2,
            clone_asset_workers: 4,
            clone_max_asset_bytes: 25 * 1024 * 1024,
            // The reference's `CRAWL_DELAY_MS` / `CRAWL_CONCURRENCY`: half a second between
            // requests to one origin, two in flight. A crawl is not a scraper.
            rerank_api_base: None,
            rerank_api_key: None,
            rerank_model: "bge-reranker-v2-m3".to_string(),
            relevance_threshold: 0.0,
            embed_api_base: None,
            embed_api_key: None,
            embed_model: "text-embedding-3-small".to_string(),
            // The default model's width. Another model needs `FERRET_EMBED_DIMENSIONS` set to its
            // width; the client refuses an answer whose vectors do not match.
            embed_dimensions: 1536,
            context_rank: false,
            auth_state_path: None,
            cdp_url: None,
            auth_write_back: false,
            // The reference's default: harden an anti-bot escalation, not every render.
            stealth: StealthMode::Auto,
            stealth_timezone: "America/New_York".to_string(),
            // The reference's default: the impersonating client is an opt-in rung, because it is
            // a heavier client and a pinned identity, not a strictly better HTTP.
            fetch_tls: TlsTier::Off,
            fetch_tls_profile: None,
            fetch_tls_platform: None,
            learn_routing: true,
            // The reference's `tlsSuccessThreshold`.
            tls_success_threshold: 3,
            proxy_url: None,
            use_proxy: true,
            // Loopback never leaves the machine through a proxy. A local test server behind a
            // remote proxy is a mystery nobody needs.
            no_proxy: vec![
                "localhost".to_string(),
                "127.0.0.1".to_string(),
                "::1".to_string(),
            ],
            crawl_delay_ms: 500,
            crawl_concurrency: 2,
        }
    }
}

/// `$FERRET_DATA_DIR` default. Falls back to the current directory when there is
/// no home directory, which happens in some CI containers; a working directory is
/// a better answer than a panic at startup.
pub fn default_data_dir() -> PathBuf {
    match std::env::var_os("HOME") {
        Some(home) if !home.is_empty() => PathBuf::from(home).join(".ferret"),
        _ => PathBuf::from(".ferret"),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config file {path} could not be read: {source}")]
    Unreadable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("config file {path} is invalid: {message}")]
    Invalid { path: PathBuf, message: String },
    #[error("{field} must be {expectation}, got {value}")]
    OutOfRange {
        field: &'static str,
        expectation: &'static str,
        value: String,
    },
    #[error("{field} is not a valid value: {value}")]
    NotParsable { field: &'static str, value: String },
}

/// The config file this process reads: `FERRET_CONFIG`, else `<data dir>/config.toml`.
///
/// The directory is resolved from the environment only: a `data_dir` inside the file cannot decide
/// where the file is, which is the usual convention and avoids a chicken-and-egg read. One function
/// so the reader and the writer (`ferret config --set`) cannot disagree about the path.
pub fn config_file_path(env: &BTreeMap<String, String>) -> PathBuf {
    let probe_dir = env
        .get("FERRET_DATA_DIR")
        .filter(|v| !v.trim().is_empty())
        .map(|v| expand_tilde(v))
        .unwrap_or_else(default_data_dir);
    env.get("FERRET_CONFIG")
        .filter(|v| !v.trim().is_empty())
        .map(|v| expand_tilde(v))
        .unwrap_or_else(|| probe_dir.join("config.toml"))
}

impl Config {
    /// Read the process environment and the config file, then resolve.
    pub fn load() -> Result<Self, ConfigError> {
        let env: BTreeMap<String, String> = std::env::vars().collect();
        let path = config_file_path(&env);

        let file = if path.is_file() {
            Some(
                std::fs::read_to_string(&path).map_err(|source| ConfigError::Unreadable {
                    path: path.clone(),
                    source,
                })?,
            )
        } else {
            None
        };

        let mut cfg = Self::load_with(&env, file.as_deref()).map_err(|e| match e {
            ConfigError::Invalid { message, .. } => ConfigError::Invalid {
                path: path.clone(),
                message,
            },
            other => other,
        })?;
        cfg.data_dir = expand_tilde(&cfg.data_dir.to_string_lossy());
        Ok(cfg)
    }

    /// Resolve from explicit inputs. The whole point of this entry point is that
    /// precedence can be tested without touching the process environment.
    pub fn load_with(
        env: &BTreeMap<String, String>,
        file_toml: Option<&str>,
    ) -> Result<Self, ConfigError> {
        let mut cfg = Config::default();

        if let Some(raw) = file_toml {
            let layer: PartialConfig = toml::from_str(raw).map_err(|e| ConfigError::Invalid {
                path: PathBuf::from("<file>"),
                message: e.to_string(),
            })?;
            layer.overlay(&mut cfg);
        }

        env_layer(env)?.overlay(&mut cfg);

        cfg.data_dir = expand_tilde(&cfg.data_dir.to_string_lossy());
        cfg.validate()?;
        Ok(cfg)
    }

    /// Where the cache database lives.
    ///
    /// A method rather than a field, so a config file cannot put the database somewhere
    /// the digest-checked schema is not. The file is `<dataDir>/cache.db`; the name is
    /// this build's own because the directory may be shared with another implementation
    /// and two writers on one SQLite file is not a feature.
    pub fn cache_path(&self) -> PathBuf {
        self.data_dir.join("cache.db")
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.max_response_bytes < 1024 {
            return Err(ConfigError::OutOfRange {
                field: "max_response_bytes",
                expectation: "at least 1024",
                value: self.max_response_bytes.to_string(),
            });
        }
        for (field, value) in [
            ("engine_timeout_ms", self.engine_timeout_ms),
            ("pool_soft_deadline_ms", self.pool_soft_deadline_ms),
            ("chronic_deadline_ms", self.chronic_deadline_ms),
            ("rest_base_ms", self.rest_base_ms),
            ("http_timeout_ms", self.http_timeout_ms),
            ("browser_timeout_ms", self.browser_timeout_ms),
        ] {
            if value == 0 {
                return Err(ConfigError::OutOfRange {
                    field,
                    expectation: "greater than zero",
                    value: value.to_string(),
                });
            }
        }
        if !self.relevance_threshold.is_finite() || self.relevance_threshold < 0.0 {
            return Err(ConfigError::OutOfRange {
                field: "relevance_threshold",
                expectation: "a finite number of at least zero",
                value: self.relevance_threshold.to_string(),
            });
        }
        if let Some(base) = &self.rerank_api_base {
            let base = base.trim();
            if !base.is_empty() && !(base.starts_with("http://") || base.starts_with("https://")) {
                return Err(ConfigError::OutOfRange {
                    field: "rerank_api_base",
                    expectation: "an http(s) base URL",
                    value: base.to_string(),
                });
            }
        }
        if let Some(base) = &self.embed_api_base {
            let base = base.trim();
            if !base.is_empty() && !(base.starts_with("http://") || base.starts_with("https://")) {
                return Err(ConfigError::OutOfRange {
                    field: "embed_api_base",
                    expectation: "an http(s) base URL",
                    value: base.to_string(),
                });
            }
        }
        if !(1..=8192).contains(&self.embed_dimensions) {
            return Err(ConfigError::OutOfRange {
                field: "embed_dimensions",
                expectation: "between 1 and 8192",
                value: self.embed_dimensions.to_string(),
            });
        }
        if !self.stealth_timezone.trim().is_empty()
            && !self
                .stealth_timezone
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
        {
            return Err(ConfigError::OutOfRange {
                field: "stealth_timezone",
                expectation: "an IANA timezone name",
                value: self.stealth_timezone.clone(),
            });
        }
        if let Some(url) = &self.cdp_url {
            let url = url.trim();
            let ok = url.is_empty()
                || url.starts_with("ws://")
                || url.starts_with("wss://")
                || url.starts_with("http://")
                || url.starts_with("https://");
            if !ok {
                return Err(ConfigError::OutOfRange {
                    field: "cdp_url",
                    expectation: "a ws(s):// or http(s):// DevTools endpoint",
                    value: url.to_string(),
                });
            }
        }
        if let Some(proxy) = &self.proxy_url {
            let proxy = proxy.trim();
            if !proxy.is_empty() {
                match url::Url::parse(proxy) {
                    Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => {
                        if parsed.host_str().is_none() {
                            return Err(ConfigError::OutOfRange {
                                field: "proxy_url",
                                expectation: "an http(s) proxy URL with a host",
                                value: proxy.to_string(),
                            });
                        }
                    }
                    _ => {
                        return Err(ConfigError::OutOfRange {
                            field: "proxy_url",
                            expectation: "an http(s) proxy URL, e.g. http://127.0.0.1:3128",
                            value: proxy.to_string(),
                        });
                    }
                }
            }
        }
        if self.tls_success_threshold < 1 {
            return Err(ConfigError::OutOfRange {
                field: "tls_success_threshold",
                expectation: "at least 1",
                value: self.tls_success_threshold.to_string(),
            });
        }
        if self.embed_model.trim().is_empty() {
            return Err(ConfigError::OutOfRange {
                field: "embed_model",
                expectation: "a non-empty model name",
                value: self.embed_model.clone(),
            });
        }
        if self.data_dir.as_os_str().is_empty() {
            return Err(ConfigError::OutOfRange {
                field: "data_dir",
                expectation: "a non-empty path",
                value: String::new(),
            });
        }
        if self.clone_reserved.is_empty() || self.clone_reserved.contains('/') {
            return Err(ConfigError::OutOfRange {
                field: "clone_reserved",
                expectation: "a non-empty directory name without slashes",
                value: self.clone_reserved.clone(),
            });
        }
        for (field, value) in [
            ("clone_page_workers", self.clone_page_workers),
            ("clone_asset_workers", self.clone_asset_workers),
            ("crawl_concurrency", self.crawl_concurrency),
        ] {
            if value == 0 {
                return Err(ConfigError::OutOfRange {
                    field,
                    expectation: "greater than zero",
                    value: value.to_string(),
                });
            }
        }
        if self.clone_max_asset_bytes == 0 {
            return Err(ConfigError::OutOfRange {
                field: "clone_max_asset_bytes",
                expectation: "greater than zero",
                value: self.clone_max_asset_bytes.to_string(),
            });
        }
        Ok(())
    }
}

/// Lift the known `FERRET_*` variables into a layer.
///
/// Unknown `FERRET_` variables are ignored on purpose: an unrelated marker such
/// as `FERRET_CI=1` must not fail startup. A *known* variable with a bad value
/// still fails, and names the field.
fn env_layer(env: &BTreeMap<String, String>) -> Result<PartialConfig, ConfigError> {
    fn get<'a>(env: &'a BTreeMap<String, String>, suffix: &str) -> Option<&'a str> {
        env.get(&format!("FERRET_{suffix}"))
            .map(String::as_str)
            .filter(|v| !v.trim().is_empty())
    }

    fn number<T: std::str::FromStr>(
        env: &BTreeMap<String, String>,
        suffix: &str,
        field: &'static str,
    ) -> Result<Option<T>, ConfigError> {
        match get(env, suffix) {
            None => Ok(None),
            Some(raw) => raw
                .trim()
                .parse::<T>()
                .map(Some)
                .map_err(|_| ConfigError::NotParsable {
                    field,
                    value: raw.to_string(),
                }),
        }
    }

    Ok(PartialConfig {
        data_dir: get(env, "DATA_DIR").map(PathBuf::from),
        mirror_dir: get(env, "MIRROR_DIR").map(PathBuf::from),
        clone_reserved: get(env, "CLONE_RESERVED").map(str::to_string),
        clone_page_workers: number(env, "CLONE_PAGE_WORKERS", "clone_page_workers")?,
        clone_asset_workers: number(env, "CLONE_ASSET_WORKERS", "clone_asset_workers")?,
        clone_max_asset_bytes: number(env, "CLONE_MAX_ASSET_BYTES", "clone_max_asset_bytes")?,
        rerank_api_base: get(env, "RERANK_API_BASE").map(str::to_string),
        rerank_api_key: get(env, "RERANK_API_KEY").map(str::to_string),
        rerank_model: get(env, "RERANK_MODEL").map(str::to_string),
        relevance_threshold: get(env, "RELEVANCE_THRESHOLD")
            .map(|raw| raw.trim().parse::<f64>())
            .transpose()
            .map_err(|_| ConfigError::NotParsable {
                field: "relevance_threshold",
                value: get(env, "RELEVANCE_THRESHOLD")
                    .unwrap_or_default()
                    .to_string(),
            })?,
        embed_api_base: get(env, "EMBED_API_BASE").map(str::to_string),
        embed_api_key: get(env, "EMBED_API_KEY").map(str::to_string),
        embed_model: get(env, "EMBED_MODEL").map(str::to_string),
        embed_dimensions: number(env, "EMBED_DIMENSIONS", "embed_dimensions")?,
        auth_state_path: get(env, "AUTH_STATE_PATH").map(PathBuf::from),
        cdp_url: get(env, "CDP_URL").map(str::to_string),
        auth_write_back: get(env, "AUTH_WRITE_BACK")
            .map(|raw| parse_flag(raw, "auth_write_back"))
            .transpose()?,
        stealth: get(env, "STEALTH")
            .map(|raw| {
                StealthMode::parse(raw).ok_or_else(|| ConfigError::NotParsable {
                    field: "stealth",
                    value: raw.to_string(),
                })
            })
            .transpose()?,
        stealth_timezone: get(env, "STEALTH_TIMEZONE").map(str::to_string),
        fetch_tls: get(env, "FETCH_TLS")
            .map(|raw| {
                TlsTier::parse(raw).ok_or_else(|| ConfigError::NotParsable {
                    field: "fetch_tls",
                    value: raw.to_string(),
                })
            })
            .transpose()?,
        fetch_tls_profile: get(env, "FETCH_TLS_PROFILE").map(str::to_string),
        fetch_tls_platform: get(env, "FETCH_TLS_PLATFORM").map(str::to_string),
        learn_routing: get(env, "ROUTING")
            .map(|raw| parse_flag(raw, "learn_routing"))
            .transpose()?,
        tls_success_threshold: number(env, "TLS_SUCCESS_THRESHOLD", "tls_success_threshold")?,
        proxy_url: get(env, "PROXY_URL").map(str::to_string),
        use_proxy: get(env, "USE_PROXY")
            .map(|raw| parse_flag(raw, "use_proxy"))
            .transpose()?,
        no_proxy: get(env, "NO_PROXY").map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|host| !host.is_empty())
                .map(str::to_string)
                .collect()
        }),
        context_rank: get(env, "CONTEXT_RANK")
            .map(|raw| parse_flag(raw, "context_rank"))
            .transpose()?,
        crawl_delay_ms: number(env, "CRAWL_DELAY_MS", "crawl_delay_ms")?,
        crawl_concurrency: number(env, "CRAWL_CONCURRENCY", "crawl_concurrency")?,
        max_response_bytes: number(env, "MAX_RESPONSE_BYTES", "max_response_bytes")?,
        engine_timeout_ms: number(env, "ENGINE_TIMEOUT_MS", "engine_timeout_ms")?,
        pool_soft_deadline_ms: number(env, "POOL_SOFT_DEADLINE_MS", "pool_soft_deadline_ms")?,
        chronic_deadline_ms: number(env, "CHRONIC_DEADLINE_MS", "chronic_deadline_ms")?,
        rest_base_ms: number(env, "REST_BASE_MS", "rest_base_ms")?,
        http_timeout_ms: number(env, "HTTP_TIMEOUT_MS", "http_timeout_ms")?,
        user_agent: get(env, "USER_AGENT").map(str::to_string),
        engines: get(env, "ENGINES").map(|v| {
            v.split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        }),
        log: get(env, "LOG").map(str::to_string),
        browser_version: get(env, "BROWSER_VERSION").map(str::to_string),
        browser_timeout_ms: number(env, "BROWSER_TIMEOUT_MS", "browser_timeout_ms")?,
        browser_settle_ms: number(env, "BROWSER_SETTLE_MS", "browser_settle_ms")?,
        engine_profile: get(env, "ENGINE_PROFILE").map(str::to_string),
        engine_platform: get(env, "ENGINE_PLATFORM").map(str::to_string),
        brave_api_key: get(env, "BRAVE_API_KEY").map(str::to_string),
        github_token: get(env, "GITHUB_TOKEN").map(str::to_string),
        marginalia_api_key: get(env, "MARGINALIA_API_KEY").map(str::to_string),
        daemon_host: get(env, "DAEMON_HOST").map(str::to_string),
        daemon_port: number::<u16>(env, "DAEMON_PORT", "daemon_port")?,
        fetch_resolved_guard: match get(env, "FETCH_RESOLVED_GUARD") {
            None => None,
            Some(raw) => Some(parse_flag(raw, "fetch_resolved_guard")?),
        },
        fetch_allow_private: match get(env, "FETCH_ALLOW_PRIVATE") {
            None => None,
            Some(raw) => Some(parse_flag(raw, "fetch_allow_private")?),
        },
        cache_enabled: match get(env, "CACHE_ENABLED") {
            None => None,
            Some(raw) => Some(match raw.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => true,
                "0" | "false" | "no" | "off" => false,
                other => {
                    return Err(ConfigError::NotParsable {
                        field: "cache_enabled",
                        value: other.to_string(),
                    });
                }
            }),
        },
        cache_ttl_search: number(env, "CACHE_TTL_SEARCH", "cache_ttl_search")?,
        cache_ttl_content: number(env, "CACHE_TTL_CONTENT", "cache_ttl_content")?,
    })
}

/// One boolean spelling for every flag, so a new knob cannot invent a third dialect.
fn parse_flag(raw: &str, field: &'static str) -> Result<bool, ConfigError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        other => Err(ConfigError::NotParsable {
            field,
            value: other.to_string(),
        }),
    }
}

impl Config {
    /// The proxy URL in force, or `None` for a direct connection.
    pub fn effective_proxy(&self) -> Option<&str> {
        if !self.use_proxy {
            return None;
        }
        self.proxy_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
    }

    /// The `no_proxy` hosts, loopback always included.
    ///
    /// Deduplicated and lowercased, because a proxy bypass list is matched case-insensitively and an
    /// entry written twice is a longer list to read, not a stronger rule.
    pub fn no_proxy_hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = Vec::new();
        for host in ["localhost", "127.0.0.1", "::1"]
            .into_iter()
            .map(str::to_string)
            .chain(self.no_proxy.iter().map(|host| host.trim().to_lowercase()))
        {
            if !host.is_empty() && !hosts.contains(&host) {
                hosts.push(host);
            }
        }
        hosts
    }

    /// The bypass list as the comma-separated string the proxy clients take.
    pub fn no_proxy_string(&self) -> String {
        self.no_proxy_hosts().join(",")
    }
}

/// Expand a leading `~` or `~/`.
fn expand_tilde(raw: &str) -> PathBuf {
    if raw == "~" {
        return std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("~"));
    }
    if let (Some(rest), Some(home)) = (raw.strip_prefix("~/"), std::env::var_os("HOME")) {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn defaults_apply_when_nothing_is_set() {
        let cfg = Config::load_with(&BTreeMap::new(), None).unwrap();
        assert_eq!(cfg.max_response_bytes, 20 * 1024 * 1024);
        assert_eq!(cfg.pool_soft_deadline_ms, 3_500);
        assert!(cfg.engines.is_none());
    }

    #[test]
    fn file_beats_default() {
        let cfg = Config::load_with(&BTreeMap::new(), Some("max_response_bytes = 4096")).unwrap();
        assert_eq!(cfg.max_response_bytes, 4096);
        // Untouched keys keep their defaults.
        assert_eq!(cfg.engine_timeout_ms, 10_000);
    }

    #[test]
    fn env_beats_file() {
        let cfg = Config::load_with(
            &env(&[("FERRET_MAX_RESPONSE_BYTES", "8192")]),
            Some("max_response_bytes = 4096"),
        )
        .unwrap();
        assert_eq!(cfg.max_response_bytes, 8192);
    }

    #[test]
    fn an_unparsable_file_is_an_error_not_a_default() {
        let err = Config::load_with(&BTreeMap::new(), Some("this is not = = toml"));
        assert!(
            err.is_err(),
            "a broken config file must not silently fall back"
        );
    }

    #[test]
    fn an_unknown_file_key_is_an_error() {
        let err = Config::load_with(&BTreeMap::new(), Some("max_respones_bytes = 4096"));
        let msg = err.unwrap_err().to_string();
        assert!(
            msg.contains("max_respones_bytes"),
            "the error should name the typo, got: {msg}"
        );
    }

    #[test]
    fn an_unrelated_ferret_variable_is_ignored() {
        // A CI marker like FERRET_CI=1 must not fail startup.
        let cfg = Config::load_with(&env(&[("FERRET_CI", "1")]), None).unwrap();
        assert_eq!(cfg.max_response_bytes, 20 * 1024 * 1024);
    }

    #[test]
    fn the_mirror_defaults_are_under_the_data_directory() {
        let cfg = Config::load_with(&BTreeMap::new(), None).unwrap();
        assert_eq!(cfg.mirror_dir, cfg.data_dir.join("mirrors"));
        assert_eq!(cfg.clone_reserved, "_ferret");
        assert_eq!(cfg.clone_page_workers, 2);
        assert_eq!(cfg.clone_asset_workers, 4);
        assert_eq!(cfg.clone_max_asset_bytes, 25 * 1024 * 1024);
    }

    #[test]
    fn the_mirror_knobs_can_be_overridden() {
        let cfg = Config::load_with(
            &env(&[
                ("FERRET_MIRROR_DIR", "/tmp/mirrors"),
                ("FERRET_CLONE_RESERVED", "_offline"),
                ("FERRET_CLONE_PAGE_WORKERS", "3"),
                ("FERRET_CLONE_ASSET_WORKERS", "5"),
                ("FERRET_CLONE_MAX_ASSET_BYTES", "1024"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(cfg.mirror_dir, PathBuf::from("/tmp/mirrors"));
        assert_eq!(cfg.clone_reserved, "_offline");
        assert_eq!(cfg.clone_page_workers, 3);
        assert_eq!(cfg.clone_asset_workers, 5);
        assert_eq!(cfg.clone_max_asset_bytes, 1024);
    }

    #[test]
    fn the_crawl_defaults_are_polite_and_overridable() {
        let cfg = Config::load_with(&BTreeMap::new(), None).unwrap();
        assert_eq!(cfg.crawl_delay_ms, 500);
        assert_eq!(cfg.crawl_concurrency, 2);

        let cfg = Config::load_with(
            &env(&[
                ("FERRET_CRAWL_DELAY_MS", "0"),
                ("FERRET_CRAWL_CONCURRENCY", "4"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(cfg.crawl_delay_ms, 0, "zero delay is a deliberate choice");
        assert_eq!(cfg.crawl_concurrency, 4);
    }

    #[test]
    fn reranking_is_off_by_default_and_can_be_configured() {
        let cfg = Config::load_with(&BTreeMap::new(), None).unwrap();
        assert_eq!(cfg.rerank_api_base, None);
        assert_eq!(cfg.rerank_model, "bge-reranker-v2-m3");
        assert_eq!(cfg.relevance_threshold, 0.0);

        let cfg = Config::load_with(
            &env(&[
                ("FERRET_RERANK_API_BASE", "http://127.0.0.1:8080/v1"),
                ("FERRET_RERANK_API_KEY", "secret"),
                ("FERRET_RERANK_MODEL", "custom-rerank"),
                ("FERRET_RELEVANCE_THRESHOLD", "0.25"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(
            cfg.rerank_api_base.as_deref(),
            Some("http://127.0.0.1:8080/v1")
        );
        assert_eq!(cfg.rerank_api_key.as_deref(), Some("secret"));
        assert_eq!(cfg.rerank_model, "custom-rerank");
        assert_eq!(cfg.relevance_threshold, 0.25);
    }

    #[test]
    fn a_bad_rerank_endpoint_or_threshold_is_rejected() {
        let err = Config::load_with(&env(&[("FERRET_RERANK_API_BASE", "not-a-url")]), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("rerank_api_base"), "{err}");

        for bad in ["-0.1", "NaN", "inf"] {
            let err = Config::load_with(&env(&[("FERRET_RELEVANCE_THRESHOLD", bad)]), None);
            assert!(err.is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn embeddings_are_off_by_default_and_can_be_configured() {
        let cfg = Config::load_with(&BTreeMap::new(), None).unwrap();
        assert_eq!(cfg.embed_api_base, None);
        assert_eq!(cfg.embed_model, "text-embedding-3-small");
        assert_eq!(cfg.embed_dimensions, 1536);
        assert!(!cfg.context_rank);

        let cfg = Config::load_with(
            &env(&[
                ("FERRET_EMBED_API_BASE", "http://127.0.0.1:8081/v1"),
                ("FERRET_EMBED_API_KEY", "secret"),
                ("FERRET_EMBED_MODEL", "bge-m3"),
                ("FERRET_EMBED_DIMENSIONS", "1024"),
                ("FERRET_CONTEXT_RANK", "1"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(
            cfg.embed_api_base.as_deref(),
            Some("http://127.0.0.1:8081/v1")
        );
        assert_eq!(cfg.embed_api_key.as_deref(), Some("secret"));
        assert_eq!(cfg.embed_model, "bge-m3");
        assert_eq!(cfg.embed_dimensions, 1024);
        assert!(cfg.context_rank);
    }

    #[test]
    fn auth_is_off_by_default_and_can_be_configured() {
        let cfg = Config::load_with(&BTreeMap::new(), None).unwrap();
        assert_eq!(cfg.auth_state_path, None);
        assert_eq!(cfg.cdp_url, None);

        let cfg = Config::load_with(
            &env(&[
                ("FERRET_AUTH_STATE_PATH", "/tmp/state.json"),
                ("FERRET_CDP_URL", "ws://127.0.0.1:9222/devtools/browser/abc"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(
            cfg.auth_state_path.as_deref(),
            Some(std::path::Path::new("/tmp/state.json"))
        );
        assert_eq!(
            cfg.cdp_url.as_deref(),
            Some("ws://127.0.0.1:9222/devtools/browser/abc")
        );

        let err = Config::load_with(&env(&[("FERRET_CDP_URL", "127.0.0.1:9222")]), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("cdp_url"), "{err}");
    }

    #[test]
    fn stealth_defaults_to_auto_and_can_be_overridden() {
        let cfg = Config::load_with(&BTreeMap::new(), None).unwrap();
        assert_eq!(cfg.stealth, StealthMode::Auto);
        assert_eq!(cfg.stealth_timezone, "America/New_York");

        let cfg = Config::load_with(&env(&[("FERRET_STEALTH", "on")]), None).unwrap();
        assert_eq!(cfg.stealth, StealthMode::On);
        let cfg = Config::load_with(&env(&[("FERRET_STEALTH", "off")]), None).unwrap();
        assert_eq!(cfg.stealth, StealthMode::Off);

        let cfg =
            Config::load_with(&env(&[("FERRET_STEALTH_TIMEZONE", "Europe/Berlin")]), None).unwrap();
        assert_eq!(cfg.stealth_timezone, "Europe/Berlin");
    }

    #[test]
    fn auth_write_back_is_opt_in() {
        let cfg = Config::load_with(&BTreeMap::new(), None).unwrap();
        assert!(!cfg.auth_write_back);
        let cfg = Config::load_with(&env(&[("FERRET_AUTH_WRITE_BACK", "1")]), None).unwrap();
        assert!(cfg.auth_write_back);
    }

    #[test]
    fn the_proxy_is_off_until_a_url_is_configured_and_can_be_bypassed() {
        let cfg = Config::load_with(&BTreeMap::new(), None).unwrap();
        assert_eq!(cfg.effective_proxy(), None);
        assert!(cfg.no_proxy_hosts().iter().any(|host| host == "127.0.0.1"));

        let cfg = Config::load_with(
            &env(&[
                ("FERRET_PROXY_URL", "http://user:pass@127.0.0.1:3128"),
                ("FERRET_NO_PROXY", "example.com, .internal"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(
            cfg.effective_proxy(),
            Some("http://user:pass@127.0.0.1:3128")
        );
        let bypass = cfg.no_proxy_hosts();
        assert!(bypass.iter().any(|host| host == "example.com"));
        assert!(bypass.iter().any(|host| host == ".internal"));
        assert!(bypass.iter().any(|host| host == "localhost"));

        let cfg = Config::load_with(
            &env(&[
                ("FERRET_PROXY_URL", "http://127.0.0.1:3128"),
                ("FERRET_USE_PROXY", "0"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(cfg.effective_proxy(), None, "use_proxy=0 goes direct");
    }

    #[test]
    fn a_bad_proxy_url_is_rejected() {
        for bad in ["127.0.0.1:3128", "socks5://127.0.0.1:1080", "not a url"] {
            let err = Config::load_with(&env(&[("FERRET_PROXY_URL", bad)]), None);
            let message = err.unwrap_err().to_string();
            assert!(message.contains("proxy_url"), "{bad}: {message}");
        }
    }

    #[test]
    fn routing_is_on_by_default_and_can_be_turned_off() {
        let cfg = Config::load_with(&BTreeMap::new(), None).unwrap();
        assert!(cfg.learn_routing);
        assert_eq!(cfg.tls_success_threshold, 3);

        let cfg = Config::load_with(
            &env(&[
                ("FERRET_ROUTING", "0"),
                ("FERRET_TLS_SUCCESS_THRESHOLD", "5"),
            ]),
            None,
        )
        .unwrap();
        assert!(!cfg.learn_routing);
        assert_eq!(cfg.tls_success_threshold, 5);

        let err = Config::load_with(&env(&[("FERRET_TLS_SUCCESS_THRESHOLD", "0")]), None);
        assert!(err.is_err());
    }

    #[test]
    fn the_tls_tier_is_off_by_default_and_can_be_enabled() {
        let cfg = Config::load_with(&BTreeMap::new(), None).unwrap();
        assert_eq!(cfg.fetch_tls, TlsTier::Off);
        assert_eq!(cfg.fetch_tls_profile, None);

        let cfg = Config::load_with(
            &env(&[
                ("FERRET_FETCH_TLS", "auto"),
                ("FERRET_FETCH_TLS_PROFILE", "chrome142"),
                ("FERRET_FETCH_TLS_PLATFORM", "windows"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(cfg.fetch_tls, TlsTier::Auto);
        assert_eq!(cfg.fetch_tls_profile.as_deref(), Some("chrome142"));
        assert_eq!(cfg.fetch_tls_platform.as_deref(), Some("windows"));

        let err = Config::load_with(&env(&[("FERRET_FETCH_TLS", "sometimes")]), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("fetch_tls"), "{err}");
    }

    #[test]
    fn an_unknown_stealth_mode_or_timezone_is_rejected() {
        let err = Config::load_with(&env(&[("FERRET_STEALTH", "sometimes")]), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("stealth"), "{err}");
        let err = Config::load_with(
            &env(&[("FERRET_STEALTH_TIMEZONE", "America/New York")]),
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("stealth_timezone"), "{err}");
    }

    #[test]
    fn a_bad_embedding_endpoint_or_width_is_rejected() {
        let err = Config::load_with(&env(&[("FERRET_EMBED_API_BASE", "nope")]), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("embed_api_base"), "{err}");

        for bad in ["0", "8193"] {
            let err = Config::load_with(&env(&[("FERRET_EMBED_DIMENSIONS", bad)]), None);
            let msg = err.unwrap_err().to_string();
            assert!(msg.contains("embed_dimensions"), "{bad}: {msg}");
        }
    }

    #[test]
    fn zero_crawl_concurrency_is_rejected() {
        let err = Config::load_with(&env(&[("FERRET_CRAWL_CONCURRENCY", "0")]), None);
        let msg = err.unwrap_err().to_string();
        assert!(msg.contains("crawl_concurrency"), "got: {msg}");
    }

    #[test]
    fn a_reserved_name_with_a_slash_is_rejected() {
        let err = Config::load_with(&env(&[("FERRET_CLONE_RESERVED", "a/b")]), None);
        assert!(err.is_err());
    }

    #[test]
    fn engine_list_is_split_from_a_comma_string() {
        let cfg = Config::load_with(&env(&[("FERRET_ENGINES", " Bing , ducks ,,")]), None).unwrap();
        assert_eq!(cfg.engines.unwrap(), vec!["bing", "ducks"]);
    }

    #[test]
    fn an_out_of_range_value_is_rejected() {
        let err = Config::load_with(&env(&[("FERRET_MAX_RESPONSE_BYTES", "10")]), None);
        assert!(err.is_err(), "a 10-byte cap is a configuration mistake");
    }

    #[test]
    fn zero_timeout_is_rejected() {
        let err = Config::load_with(&env(&[("FERRET_ENGINE_TIMEOUT_MS", "0")]), None);
        assert!(err.is_err());
    }

    #[test]
    fn a_non_numeric_value_names_the_field() {
        let err = Config::load_with(&env(&[("FERRET_ENGINE_TIMEOUT_MS", "soon")]), None);
        let msg = err.unwrap_err().to_string();
        assert!(msg.contains("engine_timeout_ms"), "got: {msg}");
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    use std::collections::BTreeMap;

    fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_cache_is_on_by_default() {
        let cfg = Config::load_with(&env(&[]), None).unwrap();
        assert!(cfg.cache_enabled);
        assert_eq!(cfg.cache_ttl_search, 86_400);
        assert_eq!(cfg.cache_ttl_content, 604_800);
    }

    #[test]
    fn the_cache_can_be_switched_off_and_the_ttls_changed() {
        let cfg = Config::load_with(
            &env(&[
                ("FERRET_CACHE_ENABLED", "off"),
                ("FERRET_CACHE_TTL_SEARCH", "60"),
                ("FERRET_CACHE_TTL_CONTENT", "120"),
            ]),
            None,
        )
        .unwrap();
        assert!(!cfg.cache_enabled);
        assert_eq!(cfg.cache_ttl_search, 60);
        assert_eq!(cfg.cache_ttl_content, 120);
    }

    #[test]
    fn a_nonsense_boolean_is_an_error_not_a_silent_default() {
        let err = Config::load_with(&env(&[("FERRET_CACHE_ENABLED", "maybe")]), None).unwrap_err();
        assert!(err.to_string().contains("cache_enabled"), "{err}");
    }

    #[test]
    fn the_daemon_listens_on_loopback_and_3333_by_default() {
        let cfg = Config::load_with(&env(&[]), None).unwrap();
        assert_eq!(cfg.daemon_host, "127.0.0.1");
        assert_eq!(cfg.daemon_port, 3333);
        let cfg = Config::load_with(
            &env(&[
                ("FERRET_DAEMON_HOST", "0.0.0.0"),
                ("FERRET_DAEMON_PORT", "8080"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(cfg.daemon_host, "0.0.0.0");
        assert_eq!(cfg.daemon_port, 8080);
        // A port is a number, and a bad one is an error rather than a silent 3333.
        let err = Config::load_with(&env(&[("FERRET_DAEMON_PORT", "eighty")]), None).unwrap_err();
        assert!(err.to_string().contains("daemon_port"), "{err}");
    }

    #[test]
    fn a_private_lan_address_is_opt_in() {
        let cfg = Config::load_with(&env(&[]), None).unwrap();
        assert!(!cfg.fetch_allow_private);
        let cfg = Config::load_with(&env(&[("FERRET_FETCH_ALLOW_PRIVATE", "1")]), None).unwrap();
        assert!(cfg.fetch_allow_private);
        let err = Config::load_with(&env(&[("FERRET_FETCH_ALLOW_PRIVATE", "sometimes")]), None)
            .unwrap_err();
        assert!(err.to_string().contains("fetch_allow_private"), "{err}");
    }

    #[test]
    fn the_database_lives_under_the_data_directory() {
        let cfg =
            Config::load_with(&env(&[("FERRET_DATA_DIR", "/tmp/ferret-test")]), None).unwrap();
        assert_eq!(cfg.cache_path(), PathBuf::from("/tmp/ferret-test/cache.db"));
    }

    #[test]
    fn the_file_layer_sets_the_cache_too() {
        let cfg = Config::load_with(
            &env(&[]),
            Some("cache_enabled = false\ncache_ttl_search = 5\n"),
        )
        .unwrap();
        assert!(!cfg.cache_enabled);
        assert_eq!(cfg.cache_ttl_search, 5);
    }
}
