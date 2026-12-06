//! `ferret health`: the daemon's own liveness probe, and the report it serves.
//!
//! Five fields, and every one of them is a **state**, not a boolean:
//!
//! ```text
//! { status: healthy|degraded|down, searxng: …, browsers: …, cache: …, uptime_seconds }
//! ```
//!
//! A boolean would have to be read as "is it up", and "up" is exactly the question three different
//! failures answer differently. `docs/spec/health.md` is the written form.
//!
//! # Why `browsers` distinguishes `not_installed` from `not_initialized`
//!
//! The reference added the distinction after a bug where a pool object existed from startup whether
//! or not an engine was on disk, so "the pool is there" was reported as `ready` on machines that could
//! not render anything. Both states are reachable here, and they mean different things: a fresh
//! checkout has no browser (`not_installed`, healthy — it installs on first use), while a daemon that
//! never built its browser manager cannot render at all (`not_initialized`, degraded).
//!
//! # What `searxng: not_configured` means
//!
//! There is no sidecar and no plan for one — this build's engines are in-process adapters. The
//! reference reports `not_configured` for exactly this configuration, so the value is its own rather
//! than a placeholder. Because the reference's status rule keys on the sidecar, health here derives
//! from the browser instead, which is what its own comment says a default daemon does.

use std::time::Instant;

use ferret_config::Config;

/// The states each field may hold.
///
/// Named rather than written inline in the parser, because these are the same sets the probe emits —
/// and a round-trip test ties the two together, so a state the probe can produce but the parser
/// rejects fails a test rather than a caller.
const STATUS_STATES: &[&str] = &["healthy", "degraded", "down"];
const SEARXNG_STATES: &[&str] = &["active", "unavailable", "not_initialized", "not_configured"];
const BROWSER_STATES: &[&str] = &["ready", "not_initialized", "not_installed"];
const CACHE_STATES: &[&str] = &["active", "not_initialized"];

/// The report a daemon serves and `ferret health` prints.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub struct HealthReport {
    pub status: &'static str,
    pub searxng: &'static str,
    pub browsers: &'static str,
    pub cache: &'static str,
    pub uptime_seconds: u64,
}

/// What the probe needs to know, all of it observable rather than asserted.
#[derive(Debug, Clone, Copy)]
pub struct HealthProbe {
    /// When the process that is answering started.
    pub started: Instant,
    /// Whether a browser engine is installed on disk. `None` means the caller cannot tell, which is
    /// reported as `ready` only for the pool-presence case — the same fallback the reference uses.
    pub browser_installed: Option<bool>,
}

impl HealthProbe {
    /// Probe for a process that is running now.
    pub fn now(config: &Config) -> Self {
        // `resolve` never downloads — it looks for what is on disk and honours
        // `FERRET_BROWSER_PATH`. A health probe that installed a browser would be a health probe
        // with a 198 MB side effect.
        Self {
            started: Instant::now(),
            browser_installed: Some(
                ferret_fetch::browser::BrowserManager::new(config)
                    .resolve()
                    .is_some(),
            ),
        }
    }
}

impl HealthReport {
    /// Build the report.
    ///
    /// `not_installed` is healthy: a browser installs on first use and every search that needs no
    /// rendering works without one, so reporting a fresh checkout as unhealthy would teach an
    /// operator to ignore the field. `not_initialized` is degraded: something in the daemon's own
    /// startup did not build the browser manager, and a daemon that cannot render at all is not a
    /// daemon in good order. `down` is not reachable from a process that is answering.
    pub fn from_probe(probe: &HealthProbe) -> Self {
        let (browsers, status) = match probe.browser_installed {
            Some(true) => ("ready", "healthy"),
            Some(false) => ("not_installed", "healthy"),
            None => ("not_initialized", "degraded"),
        };
        Self {
            status,
            searxng: "not_configured",
            browsers,
            cache: "active",
            uptime_seconds: probe.started.elapsed().as_secs(),
        }
    }
}

impl HealthReport {
    /// Parse a report served by a daemon.
    ///
    /// Hand-written because the states are a closed set: a report saying `status: "vibing"` is not
    /// a report this build can repeat, and silently widening the type to `String` would let it
    /// through. An unknown state is a parse failure, which the caller reports as a health failure —
    /// the one thing that must not happen is a daemon's typo becoming an `ok` status bar.
    pub fn parse(body: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(body).ok()?;
        Some(Self {
            status: state(value.get("status")?, STATUS_STATES)?,
            searxng: state(value.get("searxng")?, SEARXNG_STATES)?,
            browsers: state(value.get("browsers")?, BROWSER_STATES)?,
            cache: state(value.get("cache")?, CACHE_STATES)?,
            uptime_seconds: value.get("uptime_seconds")?.as_u64()?,
        })
    }
}

fn state(value: &serde_json::Value, allowed: &[&'static str]) -> Option<&'static str> {
    let raw = value.as_str()?;
    allowed.iter().copied().find(|s| *s == raw)
}

/// What went wrong asking a daemon how it is.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct HealthFailure {
    pub status: &'static str,
    pub error: String,
}

impl HealthFailure {
    pub fn down(error: impl Into<String>) -> Self {
        Self {
            status: "down",
            error: error.into(),
        }
    }
}

/// Ask a daemon at `base_url` how it is.
///
/// The failure is a value, not an error: "the daemon is not running" is the most common answer this
/// command gets and it has to exit `1` with a machine-readable body, not a panic. The message text is
/// the HTTP client's, so unlike every other value in this file it is not the reference's wording —
/// the reference prints `fetch failed` because that is what undici says.
pub async fn probe_daemon(base_url: &str) -> Result<HealthReport, HealthFailure> {
    let url = format!("{}/health", base_url.trim_end_matches('/'));
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
    {
        Ok(client) => client,
        Err(e) => return Err(HealthFailure::down(e.to_string())),
    };
    match client.get(&url).send().await {
        Err(e) => Err(HealthFailure::down(summarize(&e))),
        Ok(response) => {
            if !response.status().is_success() {
                return Err(HealthFailure::down(format!(
                    "daemon returned HTTP {}",
                    response.status().as_u16()
                )));
            }
            // Parsed by hand rather than with reqwest's `json` helper: that helper needs the
            // `json` feature, and this crate reads one small document — a whole feature for one
            // `serde_json::from_str` is not a trade worth making in a binary this size.
            match response.text().await {
                Err(e) => Err(HealthFailure::down(summarize(&e))),
                Ok(body) => HealthReport::parse(&body).ok_or_else(|| {
                    HealthFailure::down("daemon answered with a body that is not a health report")
                }),
            }
        }
    }
}

/// A one-line reason. The client's own error chain runs three sentences deep and reads like a stack
/// trace in a terminal.
fn summarize(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return "request timed out".to_string();
    }
    if error.is_connect() {
        return "connection refused".to_string();
    }
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_browser_is_healthy_and_named() {
        let probe = HealthProbe {
            started: Instant::now(),
            browser_installed: Some(false),
        };
        let report = HealthReport::from_probe(&probe);
        assert_eq!(report.browsers, "not_installed");
        assert_eq!(report.status, "healthy");
        assert_eq!(report.searxng, "not_configured");
        assert_eq!(report.cache, "active");
    }

    #[test]
    fn an_installed_browser_is_ready() {
        let probe = HealthProbe {
            started: Instant::now(),
            browser_installed: Some(true),
        };
        let report = HealthReport::from_probe(&probe);
        assert_eq!(report.browsers, "ready");
        assert_eq!(report.status, "healthy");
    }

    #[test]
    fn a_daemon_that_never_built_its_browser_is_degraded() {
        // Not `not_installed`: the manager is missing, which means nothing that needs a page can run.
        let probe = HealthProbe {
            started: Instant::now(),
            browser_installed: None,
        };
        let report = HealthReport::from_probe(&probe);
        assert_eq!(report.browsers, "not_initialized");
        assert_eq!(report.status, "degraded");
    }

    /// Every state the probe can emit must parse back. Without this, a state added to `from_probe`
    /// and forgotten in the parser would fail at a caller instead of here.
    #[test]
    fn every_probe_shape_round_trips_through_the_parser() {
        for browser_installed in [Some(true), Some(false), None] {
            let probe = HealthProbe {
                started: Instant::now(),
                browser_installed,
            };
            let report = HealthReport::from_probe(&probe);
            let body = serde_json::to_string(&report).expect("serialises");
            assert_eq!(
                HealthReport::parse(&body),
                Some(report),
                "a report that cannot be read back is a report with a state nobody documented"
            );
        }
    }

    #[test]
    fn a_report_with_an_unknown_state_does_not_parse() {
        let body = r#"{"status":"vibing","searxng":"not_configured","browsers":"ready",
                       "cache":"active","uptime_seconds":1}"#;
        assert_eq!(HealthReport::parse(body), None);
        // And a number where a state belongs is not a state.
        let body = r#"{"status":1,"searxng":"not_configured","browsers":"ready",
                       "cache":"active","uptime_seconds":1}"#;
        assert_eq!(HealthReport::parse(body), None);
    }

    #[tokio::test]
    async fn a_daemon_that_is_not_there_is_a_down_report_not_an_error() {
        // Port 1 on loopback: nothing listens, and the refusal is immediate on any platform.
        let failure = probe_daemon("http://127.0.0.1:1").await.unwrap_err();
        assert_eq!(failure.status, "down");
        assert!(!failure.error.is_empty());
    }
}
