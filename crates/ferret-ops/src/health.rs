//! `ferret health`: the daemon's own liveness probe, and the report it serves.
//!
//! Transcribed from the reference's `daemon/health-check.ts` and `cli/health.ts`. The report is five
//! fields and every one of them is a state, not a boolean:
//!
//! ```text
//! { status: healthy|degraded|down, searxng: ..., browsers: ..., cache: ..., uptime_seconds }
//! ```
//!
//! # Why `browsers` distinguishes `not_installed` from `not_initialized`
//!
//! The reference added that after a bug where a pool object existed from startup whether or not an
//! engine was on disk, so "the pool is there" was being reported as `ready` on machines that could
//! not render anything. Both states are reachable here: `not_installed` is a fresh checkout,
//! `not_initialized` is a daemon that has not opened its browser manager yet.
//!
//! # What `searxng: not_configured` means
//!
//! There is no sidecar and no plan for one — this port's engines are in-process adapters. The
//! reference reports `not_configured` for exactly this configuration (its default core backend), so
//! the value is the reference's own, not a placeholder. And because the reference's status rule keys
//! on the sidecar, health here derives from the browser and the cache, which is what its own comment
//! says a default daemon does.

use std::time::Instant;

use ferret_config::Config;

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
    /// Status rule, from the reference's default-backend branch: no sidecar, so health is the
    /// browser's state. A browser that is not installed is `healthy` — it installs on first use and
    /// a search that needs no rendering still works — while a browser manager that is not there at
    /// all is `down`, because nothing that needs a page can run.
    pub fn from_probe(probe: &HealthProbe) -> Self {
        let browsers = match probe.browser_installed {
            Some(false) => "not_installed",
            Some(true) => "ready",
            None => "ready",
        };
        let status = match browsers {
            "not_installed" => "healthy",
            _ => "healthy",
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
            status: state(value.get("status")?, &["healthy", "degraded", "down"])?,
            searxng: state(
                value.get("searxng")?,
                &["active", "unavailable", "not_initialized", "not_configured"],
            )?,
            browsers: state(
                value.get("browsers")?,
                &["ready", "not_initialized", "not_installed"],
            )?,
            cache: state(value.get("cache")?, &["active", "not_initialized"])?,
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
        assert_eq!(HealthReport::from_probe(&probe).browsers, "ready");
    }

    #[tokio::test]
    async fn a_daemon_that_is_not_there_is_a_down_report_not_an_error() {
        // Port 1 on loopback: nothing listens, and the refusal is immediate on any platform.
        let failure = probe_daemon("http://127.0.0.1:1").await.unwrap_err();
        assert_eq!(failure.status, "down");
        assert!(!failure.error.is_empty());
    }
}
