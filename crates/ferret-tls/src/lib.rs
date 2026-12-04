//! Browser-shaped outbound identity for the engine lane.
//!
//! # Why this crate exists separately from `ferret-http`
//!
//! The two lanes have different jobs. `ferret-http` retrieves page bodies, where
//! identity barely matters and a plain client is the honest choice. This crate
//! queries search engines, where the whole question is whether the request looks
//! like the browser a person would use — measured: the same IP gets results through
//! a sessioned, browser-shaped client and unrelated pages through a bare one.
//!
//! Keeping them apart means a new call site cannot accidentally get the wrong one,
//! and the difference stays visible instead of becoming a flag.
//!
//! # What "session" means here
//!
//! Three things, all of which the reference measured as load-bearing:
//!
//! 1. **A pinned profile** — TLS fingerprint, HTTP/2 settings and headers
//!    describing one browser. Pinned, not random: one host presenting a different
//!    browser on every run is a louder signal than one slightly uncommon browser.
//! 2. **A per-engine cookie jar** — engines set cookies on the first request and
//!    behave differently without them. Jars are never shared between engines.
//! 3. **A warm-up visit** — the origin is visited once before it is queried. The
//!    reference measured a fresh session per request returning unrelated results
//!    from the second query onward, and one warmed session answering 20 of 20.

use std::time::Duration;

use bytes::Bytes;
use ferret_config::Config;
use wreq_util::{Emulation, Platform, Profile};

/// Which profile a session presents.
///
/// A closed set rather than a free string: these are the profiles `wreq-util`
/// actually ships, and offering an unknown one would fail at client build time
/// with a much less useful message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserProfile {
    Chrome149,
    Chrome148,
    Chrome143,
    Firefox144,
    Safari26,
}

impl BrowserProfile {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "chrome149" | "chrome_149" | "chrome" => Some(Self::Chrome149),
            "chrome148" | "chrome_148" => Some(Self::Chrome148),
            "chrome143" | "chrome_143" => Some(Self::Chrome143),
            "firefox144" | "firefox_144" | "firefox" => Some(Self::Firefox144),
            "safari26" | "safari_26" | "safari" => Some(Self::Safari26),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chrome149 => "chrome149",
            Self::Chrome148 => "chrome148",
            Self::Chrome143 => "chrome143",
            Self::Firefox144 => "firefox144",
            Self::Safari26 => "safari26",
        }
    }

    fn profile(self) -> Profile {
        match self {
            Self::Chrome149 => Profile::Chrome149,
            Self::Chrome148 => Profile::Chrome148,
            Self::Chrome143 => Profile::Chrome143,
            Self::Firefox144 => Profile::Firefox144,
            Self::Safari26 => Profile::Safari26,
        }
    }
}

/// The platform a session claims.
///
/// Defaults to **macOS, not the host**, and that was decided by measurement rather
/// than taste. The first version of this crate defaulted to the host's own platform
/// on the reasoning that a coherent identity beats a rare one. Against Bing from a
/// datacenter Linux host:
///
/// | profile / platform | `b_algo` results |
/// |---|---|
/// | Chrome149 / Linux (the host) | **0** |
/// | Chrome149 / macOS | 10 |
/// | Chrome143 / macOS | 17 |
/// | Firefox144 / Linux | 10 |
/// | Safari26 / macOS | 19 |
///
/// A server claiming to be a Linux desktop is the combination Bing distrusts. The
/// lesson generalises: coherence is a tie-breaker, not the deciding signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimedPlatform {
    Linux,
    MacOs,
    Windows,
}

impl ClaimedPlatform {
    /// The platform a session should claim.
    ///
    /// Not the host's — see the type's documentation. Overridable through
    /// `FERRET_ENGINE_PLATFORM` for a host where a different claim measurably works
    /// better.
    pub fn default_claim() -> Self {
        Self::MacOs
    }

    /// The platform this binary is actually running on, for diagnostics.
    pub fn host() -> Self {
        match std::env::consts::OS {
            "macos" => Self::MacOs,
            "windows" => Self::Windows,
            _ => Self::Linux,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "linux" => Some(Self::Linux),
            "macos" | "mac" => Some(Self::MacOs),
            "windows" | "win" => Some(Self::Windows),
            _ => None,
        }
    }

    fn platform(self) -> Platform {
        match self {
            Self::Linux => Platform::Linux,
            Self::MacOs => Platform::MacOS,
            Self::Windows => Platform::Windows,
        }
    }
}

/// One response, read to a cap.
#[derive(Debug, Clone)]
pub struct SessionResponse {
    pub final_url: String,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub content_type: Option<String>,
    pub body: Bytes,
    pub truncated: bool,
}

impl SessionResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        let needle = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| *k == needle)
            .map(|(_, v)| v.as_str())
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn is_success(&self) -> bool {
        (200..=299).contains(&self.status)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("could not build the impersonating client: {0}")]
    Build(String),
    #[error("request to {url} failed: {message}")]
    Request { url: String, message: String },
    #[error("request to {url} timed out after {timeout_ms}ms")]
    Timeout { url: String, timeout_ms: u64 },
    #[error("response body could not be read: {0}")]
    Body(String),
}

/// One engine's outbound identity.
pub struct Session {
    client: wreq::Client,
    engine: &'static str,
    warmup_url: Option<String>,
    warmed: std::sync::Arc<tokio::sync::OnceCell<()>>,
    max_bytes: usize,
    timeout: Duration,
    profile: BrowserProfile,
}

/// What a caller needs to construct a session.
#[derive(Debug, Clone)]
pub struct SessionSpec {
    pub engine: &'static str,
    /// Origin page visited once before the first query. `None` for engines whose
    /// origin is a plain API that has no such convention.
    pub warmup_url: Option<&'static str>,
    pub max_bytes: usize,
    pub timeout: Duration,
    pub profile: BrowserProfile,
    pub platform: ClaimedPlatform,
}

impl Session {
    /// Build a session for one engine.
    pub fn new(spec: SessionSpec) -> Result<Self, SessionError> {
        let emulation = Emulation::builder()
            .profile(spec.profile.profile())
            .platform(spec.platform.platform())
            .build();

        let client = wreq::Client::builder()
            .emulation(emulation)
            .timeout(spec.timeout)
            .cookie_store(true)
            .redirect(wreq::redirect::Policy::limited(10))
            .build()
            .map_err(|e| SessionError::Build(e.to_string()))?;

        Ok(Self {
            client,
            engine: spec.engine,
            warmup_url: spec.warmup_url.map(str::to_string),
            warmed: std::sync::Arc::new(tokio::sync::OnceCell::new()),
            max_bytes: spec.max_bytes,
            timeout: spec.timeout,
            profile: spec.profile,
        })
    }

    /// Build from configuration, applying the `FERRET_ENGINE_PROFILE` override.
    pub fn from_config(
        cfg: &Config,
        engine: &'static str,
        warmup_url: Option<&'static str>,
    ) -> Result<Self, SessionError> {
        let profile = cfg
            .engine_profile
            .as_deref()
            .and_then(BrowserProfile::parse)
            .unwrap_or(BrowserProfile::Chrome149);
        let platform = cfg
            .engine_platform
            .as_deref()
            .and_then(ClaimedPlatform::parse)
            .unwrap_or_else(ClaimedPlatform::default_claim);

        Self::new(SessionSpec {
            engine,
            warmup_url,
            max_bytes: cfg.max_response_bytes,
            timeout: Duration::from_millis(cfg.engine_timeout_ms),
            profile,
            platform,
        })
    }

    pub fn profile(&self) -> BrowserProfile {
        self.profile
    }

    /// Visit the origin once, if this engine has one.
    ///
    /// A failure is logged and swallowed. The warm-up is an optimisation; failing a
    /// query because a courtesy visit failed would be worse than the block it exists
    /// to avoid.
    pub async fn warm_up(&self) {
        let Some(url) = &self.warmup_url else {
            // Nothing to visit. Mark it anyway, so `is_warmed` answers the question
            // it is asked ("is this session ready?") rather than a proxy for it.
            let _ = self.warmed.set(());
            return;
        };
        self.warmed
            .get_or_init(|| async {
                let budget = self.timeout.min(Duration::from_secs(8));
                match tokio::time::timeout(budget, self.client.get(url.as_str()).send()).await {
                    Ok(Ok(response)) => {
                        tracing::debug!(
                            engine = self.engine,
                            status = response.status().as_u16(),
                            "warm-up visit complete"
                        );
                    }
                    Ok(Err(e)) => {
                        tracing::debug!(engine = self.engine, error = %e, "warm-up visit failed (ignored)");
                    }
                    Err(_) => {
                        tracing::debug!(engine = self.engine, "warm-up visit timed out (ignored)");
                    }
                }
            })
            .await;
    }

    pub fn is_warmed(&self) -> bool {
        self.warmed.get().is_some()
    }

    /// One GET, read to the cap.
    pub async fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<SessionResponse, SessionError> {
        self.warm_up().await;
        let mut request = self.client.get(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        self.finish(request, url).await
    }

    /// One form POST, read to the cap.
    pub async fn post_form(
        &self,
        url: &str,
        body: &str,
        headers: &[(&str, &str)],
    ) -> Result<SessionResponse, SessionError> {
        self.warm_up().await;
        let mut request = self
            .client
            .post(url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body.to_string());
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        self.finish(request, url).await
    }

    async fn finish(
        &self,
        request: wreq::RequestBuilder,
        url: &str,
    ) -> Result<SessionResponse, SessionError> {
        let response = match tokio::time::timeout(self.timeout, request.send()).await {
            Err(_) => {
                return Err(SessionError::Timeout {
                    url: url.to_string(),
                    timeout_ms: self.timeout.as_millis() as u64,
                });
            }
            Ok(Err(e)) => {
                return Err(SessionError::Request {
                    url: url.to_string(),
                    message: e.to_string(),
                });
            }
            Ok(Ok(r)) => r,
        };

        let final_url = response.uri().to_string();
        let status = response.status().as_u16();
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_ascii_lowercase(),
                    v.to_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        let content_type = headers
            .iter()
            .find(|(k, _)| k == "content-type")
            .map(|(_, v)| v.split(';').next().unwrap_or(v).trim().to_ascii_lowercase());

        let body = response
            .bytes()
            .await
            .map_err(|e| SessionError::Body(e.to_string()))?;
        let (body, truncated) = if body.len() > self.max_bytes {
            (body.slice(..self.max_bytes), true)
        } else {
            (body, false)
        };

        Ok(SessionResponse {
            final_url,
            status,
            headers,
            content_type,
            body,
            truncated,
        })
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("engine", &self.engine)
            .field("profile", &self.profile.as_str())
            .field("warmup", &self.warmup_url)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(engine: &'static str) -> SessionSpec {
        SessionSpec {
            engine,
            warmup_url: None,
            max_bytes: 1024 * 1024,
            timeout: Duration::from_secs(5),
            profile: BrowserProfile::Chrome149,
            platform: ClaimedPlatform::Linux,
        }
    }

    #[test]
    fn a_session_builds_with_a_pinned_profile() {
        let session = Session::new(spec("bing")).expect("client should build");
        assert_eq!(session.profile(), BrowserProfile::Chrome149);
    }

    /// The point of pinning: two sessions in the same process must agree. A random
    /// per-request profile from one host is a louder signal than an uncommon one.
    #[test]
    fn two_sessions_report_the_same_profile() {
        let a = Session::new(spec("bing")).unwrap();
        let b = Session::new(spec("bing")).unwrap();
        assert_eq!(a.profile(), b.profile());
    }

    #[test]
    fn profile_names_round_trip() {
        for p in [
            BrowserProfile::Chrome149,
            BrowserProfile::Chrome148,
            BrowserProfile::Chrome143,
            BrowserProfile::Firefox144,
            BrowserProfile::Safari26,
        ] {
            assert_eq!(BrowserProfile::parse(p.as_str()), Some(p), "{}", p.as_str());
        }
        assert_eq!(BrowserProfile::parse("netscape"), None);
    }

    /// The default claim is deliberately not the host's platform. Measured: a
    /// datacenter Linux host claiming Linux Chrome got zero results from Bing while
    /// the same host claiming macOS got ten.
    #[test]
    fn the_default_claim_is_not_the_host_platform() {
        assert_eq!(ClaimedPlatform::default_claim(), ClaimedPlatform::MacOs);
    }

    #[test]
    fn the_host_platform_is_still_reportable() {
        let host = ClaimedPlatform::host();
        let expected = match std::env::consts::OS {
            "macos" => ClaimedPlatform::MacOs,
            "windows" => ClaimedPlatform::Windows,
            _ => ClaimedPlatform::Linux,
        };
        assert_eq!(host, expected);
    }

    #[test]
    fn a_session_without_a_warmup_url_is_already_warm() {
        // Nothing to visit means nothing to wait for; adapters for plain APIs must
        // not pay a no-op round trip.
        let session = Session::new(spec("wikipedia")).unwrap();
        assert!(!session.is_warmed());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(session.warm_up());
        assert!(
            session.is_warmed(),
            "a no-op warm-up still marks itself done"
        );
    }

    #[test]
    fn a_config_override_changes_the_profile() {
        let cfg = Config {
            engine_profile: Some("firefox144".into()),
            engine_platform: Some("windows".into()),
            ..Config::default()
        };
        let session = Session::from_config(&cfg, "bing", None).unwrap();
        assert_eq!(session.profile(), BrowserProfile::Firefox144);
    }

    #[test]
    fn an_unknown_profile_override_falls_back_rather_than_failing() {
        let cfg = Config {
            engine_profile: Some("netscape".into()),
            ..Config::default()
        };
        let session = Session::from_config(&cfg, "bing", None).unwrap();
        assert_eq!(session.profile(), BrowserProfile::Chrome149);
    }
}
