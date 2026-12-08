//! `ferret warmup`: pay the one-time costs before the first real request.
//!
//! Every expensive thing this build does on a cold start is a *local* preparation: opening the store
//! applies migrations, building the HTTP client resolves the TLS backend, building the TLS rung
//! loads its profile, and launching the browser reads a profile directory and starts a process. The
//! first real request pays all of that, which is why the first fetch after a reboot is slow and the
//! second is not.
//!
//! This command pays them, once, and says which ones worked. It deliberately performs **no search**
//! and writes **no cache rows**: a warmup that changes what later commands answer is not a warmup,
//! and one that calls a metered engine would be a bill the caller did not ask for.
//!
//! A subsystem that is not configured is `skipped`, never `failed` — the same rule as `doctor`: the
//! keyless default is not a defect.

use std::time::Instant;

use ferret_config::Config;

/// One prepared (or deliberately not prepared) subsystem.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct WarmupCheck {
    pub name: String,
    pub status: &'static str,
    pub detail: String,
    /// How long this step took, in milliseconds.
    pub elapsed_ms: u64,
}

/// What `ferret warmup` reports.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Warmup {
    /// True when nothing failed. `skipped` does not count.
    pub ok: bool,
    pub checks: Vec<WarmupCheck>,
    pub elapsed_ms: u64,
}

impl Warmup {
    fn push(&mut self, name: &str, status: &'static str, detail: String, elapsed_ms: u64) {
        self.checks.push(WarmupCheck {
            name: name.to_string(),
            status,
            detail,
            elapsed_ms,
        });
    }
}

/// Prepare every subsystem this configuration uses.
pub async fn warmup(config: &Config) -> Warmup {
    let started = Instant::now();
    let mut report = Warmup {
        ok: true,
        checks: Vec::new(),
        elapsed_ms: 0,
    };

    // The store: opening applies migrations, which is the cost the first `cache` call pays. The
    // directory is created here for the same reason a first run creates it.
    let step = Instant::now();
    // `Store::open` takes the database file, not the directory, and creates its parent.
    match ferret_store::Store::open(&config.cache_path()) {
        Ok(store) => {
            let detail = match store.stats() {
                Ok(stats) => format!("{} pages cached, schema current", stats.pages),
                // Opening is the check: a store that opens but cannot count is still warm.
                Err(_) => "opened, schema current".to_string(),
            };
            report.push("store", "ok", detail, step.elapsed().as_millis() as u64);
        }
        Err(error) => {
            report.ok = false;
            report.push(
                "store",
                "failed",
                error.to_string(),
                step.elapsed().as_millis() as u64,
            );
        }
    }

    // The HTTP client: this is where the TLS backend and the proxy configuration are resolved.
    let step = Instant::now();
    match ferret_http::HttpClient::new(config) {
        Ok(_) => report.push(
            "http",
            "ok",
            match config.effective_proxy() {
                Some(proxy) => format!("client built through the proxy at {proxy}"),
                None => "client built (direct)".to_string(),
            },
            step.elapsed().as_millis() as u64,
        ),
        Err(error) => {
            report.ok = false;
            report.push(
                "http",
                "failed",
                error.to_string(),
                step.elapsed().as_millis() as u64,
            );
        }
    }

    // The browser: resolve is a disk look; a launch is the part worth warming.
    let step = Instant::now();
    let fetcher = ferret_fetch::Fetcher::from_config(config);
    match fetcher {
        Ok(fetcher) => {
            let manager = fetcher.browser();
            match manager.resolve() {
                None => report.push(
                    "browser",
                    "skipped",
                    "not installed — JS-rendered pages need it; `ferret browser install`"
                        .to_string(),
                    step.elapsed().as_millis() as u64,
                ),
                Some(source) => match ferret_fetch::browser::session::launch_stealth(
                    &source,
                    &config.stealth_timezone,
                    config.effective_proxy(),
                )
                .await
                {
                    Ok(session) => {
                        let user_agent = session.user_agent.clone();
                        session.close().await;
                        report.push(
                            "browser",
                            "ok",
                            format!(
                                "hardened session launched and closed ({})",
                                user_agent.unwrap_or_else(|| "<unknown UA>".to_string())
                            ),
                            step.elapsed().as_millis() as u64,
                        );
                    }
                    Err(error) => {
                        report.ok = false;
                        report.push(
                            "browser",
                            "failed",
                            format!("launch failed: {error}"),
                            step.elapsed().as_millis() as u64,
                        );
                    }
                },
            }
        }
        Err(error) => {
            report.ok = false;
            report.push(
                "browser",
                "failed",
                error.to_string(),
                step.elapsed().as_millis() as u64,
            );
        }
    }

    // The model services are reported, not contacted: a warmup must not spend a caller's quota.
    let step = Instant::now();
    let mut services = Vec::new();
    if let Some(base) = config
        .embed_api_base
        .as_deref()
        .filter(|b| !b.trim().is_empty())
    {
        services.push(format!("embeddings at {base} ({})", config.embed_model));
    }
    if let Some(base) = config
        .rerank_api_base
        .as_deref()
        .filter(|b| !b.trim().is_empty())
    {
        services.push(format!("rerank at {base} ({})", config.rerank_model));
    }
    if services.is_empty() {
        report.push(
            "models",
            "skipped",
            "no embedding or reranking service configured".to_string(),
            step.elapsed().as_millis() as u64,
        );
    } else {
        report.push(
            "models",
            "ok",
            format!("configured, not contacted: {}", services.join("; ")),
            step.elapsed().as_millis() as u64,
        );
    }

    report.elapsed_ms = started.elapsed().as_millis() as u64;
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(tag: &str) -> Config {
        Config {
            data_dir: std::env::temp_dir().join(format!(
                "ferret-warmup-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            )),
            ..Config::default()
        }
    }

    #[tokio::test]
    async fn a_warmup_prepares_the_store_and_the_client_and_never_fails_on_an_absent_browser() {
        let config = config("basic");
        let report = warmup(&config).await;
        let names: Vec<&str> = report.checks.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["store", "http", "browser", "models"],
            "{report:?}"
        );
        assert_eq!(report.checks[0].status, "ok", "{report:?}");
        assert_eq!(report.checks[1].status, "ok", "{report:?}");
        // No browser on this machine is the keyless default, not a failure.
        assert!(
            matches!(report.checks[2].status, "ok" | "skipped"),
            "{report:?}"
        );
        assert_eq!(report.checks[3].status, "skipped", "no service configured");
        assert!(report.ok, "{report:?}");
        assert!(report.elapsed_ms >= report.checks[0].elapsed_ms);
    }

    #[tokio::test]
    async fn a_configured_service_is_reported_without_being_contacted() {
        let mut config = config("models");
        config.embed_api_base = Some("https://embed.invalid/v1".to_string());
        config.rerank_api_base = Some("https://rerank.invalid/v1".to_string());
        let report = warmup(&config).await;
        let models = report
            .checks
            .iter()
            .find(|check| check.name == "models")
            .expect("a models row");
        assert_eq!(models.status, "ok");
        assert!(models.detail.contains("not contacted"), "{}", models.detail);
        assert!(models.detail.contains("embed.invalid"), "{}", models.detail);
    }
}
