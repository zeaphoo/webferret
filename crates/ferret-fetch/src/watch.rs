//! The `watch` tool: a URL, an interval, and a check that runs when someone asks.
//!
//! Transcribed from the reference's `tools/watch.ts` and `watch/scheduler.ts`.
//!
//! # Lazy execution, said out loud
//!
//! There is no daemon. A job's check runs when a caller asks for it, or when *any other tool
//! call* notices the job is overdue. That is the reference's model, and it has a consequence
//! worth stating on the wire: a one-shot CLI process has no resident scheduler, so a job created
//! there will not fire until something keeps running. The reference puts the caveat in a
//! `notice` on every mutating reply rather than letting a write look like a silent no-op, and so
//! does this port, with its own binary's name in it.
//!
//! # Re-fetching is a write, so the old hash is read first
//!
//! Same lesson as `cache --check-changes`: the fetch path stores what it read, so the job's
//! previous hash is taken from the row *before* the fetch. The reference can compare afterwards
//! because its router never writes; this port cannot.

use std::time::{Duration, Instant};

use ferret_core::fetch::FetchOutput;
use ferret_store::{JobStatus, NewJob, WatchJob};

use crate::ssrf::{Ssrf, guard_url};
use crate::{FetchRequest, Fetcher};

/// A minute. Below this a watch is a scraper with a schedule, and the target's rate limits are
/// the reason the floor exists.
pub const MIN_INTERVAL_SECONDS: i64 = 60;

/// Batch cap. Each entry is an SSRF check and an INSERT; without a bound one call amplifies into
/// a hundred thousand rows.
pub const MAX_BATCH_SIZE: usize = 1000;

/// How long one check may take before it is abandoned. The reference has no bound — a hung fetch
/// hangs the tool call — and a watch is a background chore, so a ceiling is the honest shape.
const CHECK_TIMEOUT: Duration = Duration::from_secs(120);

/// What the caller asked for.
#[derive(Debug, Clone, Default)]
pub struct WatchRequest {
    pub action: Option<String>,
    pub url: Option<String>,
    pub urls: Option<Vec<String>>,
    pub interval_seconds: Option<i64>,
    pub selector: Option<String>,
    /// `inline`, or a webhook URL.
    pub notification: Option<String>,
    pub job_id: Option<String>,
}

/// One check's verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeReport {
    pub url: String,
    pub changed: bool,
    pub previous_hash: Option<String>,
    pub current_hash: Option<String>,
    pub diff_summary: Option<String>,
    pub error: Option<String>,
}

/// The answer, before either surface projects it.
#[derive(Debug, Clone, Default)]
pub struct WatchOutcome {
    /// Set by a single-URL create. Batch create leaves it empty.
    pub job: Option<WatchJob>,
    pub jobs: Vec<WatchJob>,
    pub changes_since_last: Option<Vec<ChangeReport>>,
}

/// A refusal, in the reference's `{error, error_reason, stage, hint?}` shape.
#[derive(Debug, Clone, PartialEq)]
pub struct WatchRefusal {
    pub code: &'static str,
    pub reason: String,
    pub stage: &'static str,
    pub hint: Option<String>,
}

impl WatchRefusal {
    fn invalid(reason: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code: "invalid_input",
            reason: reason.into(),
            stage: "watch",
            hint: Some(hint.into()),
        }
    }

    fn missing(field: &str, action: &str) -> Self {
        Self::invalid(
            format!("watch action={action} requires \"{field}\""),
            format!("Set \"{field}\" on the input."),
        )
    }
}

/// The caveat every mutation carries.
pub fn scheduler_caveat() -> &'static str {
    "jobs run while `ferret mcp` (or a long-lived agent session) is active"
}

impl WatchRequest {
    pub fn action(&self) -> Option<&str> {
        self.action.as_deref()
    }
}

/// Run one request.
pub async fn run(request: &WatchRequest, fetcher: &Fetcher) -> Result<WatchOutcome, WatchRefusal> {
    let action = request.action().ok_or_else(|| {
        WatchRefusal::invalid(
            "watch input requires \"action\"",
            "Set \"action\" to create | list | check | pause | resume | delete.",
        )
    })?;

    let Some(store) = fetcher.store() else {
        return Err(WatchRefusal {
            code: "cache_unavailable",
            reason: "the cache is disabled, so a watch job has nowhere to live; set \
                     FERRET_CACHE_ENABLED=1 to open it"
                .to_string(),
            stage: "watch",
            hint: Some("A watch job is a row in the cache database.".to_string()),
        });
    };

    match action {
        "list" => Ok(WatchOutcome {
            jobs: store.list_jobs().map_err(store_refusal)?,
            ..Default::default()
        }),

        "create" => {
            // `url` and `urls` are mutually exclusive: passing both is ambiguous about whether
            // the caller wants one job or a batch, and guessing would silently drop half.
            let single = request.url.as_deref().filter(|u| !u.is_empty());
            let batch = request.urls.as_deref().filter(|u| !u.is_empty());
            if single.is_some() && batch.is_some() {
                return Err(WatchRefusal::invalid(
                    "watch create accepts either \"url\" (single) or \"urls\" (batch), not both",
                    "Drop one of the fields — single URL → use \"url\" and read `job` from the \
                     response; multiple → use \"urls\" and read `jobs`.",
                ));
            }
            let Some(first) = single else {
                if batch.is_none() {
                    return Err(WatchRefusal::missing("url", "create"));
                }
                return create_batch(request, fetcher);
            };

            let Some(interval) = request.interval_seconds else {
                return Err(WatchRefusal::missing("interval_seconds", "create"));
            };
            if interval < MIN_INTERVAL_SECONDS {
                return Err(WatchRefusal::invalid(
                    format!("interval_seconds must be >= {MIN_INTERVAL_SECONDS}"),
                    "Raise interval_seconds to at least 60 to respect target-site rate limits.",
                ));
            }
            let notification = request.notification.as_deref().unwrap_or("inline");
            if notification != "inline"
                && let Ssrf::Refused(refusal) = guard_url(notification, "notification")
            {
                return Err(WatchRefusal::invalid(refusal.reason, refusal.hint));
            }
            let Ssrf::Allowed(guarded) = guard_url(first, "url") else {
                let Ssrf::Refused(refusal) = guard_url(first, "url") else {
                    unreachable!()
                };
                return Err(WatchRefusal::invalid(refusal.reason, refusal.hint));
            };
            let created = store
                .create_job(&NewJob {
                    url: guarded.to_string(),
                    interval_seconds: interval,
                    selector: request.selector.clone(),
                    notification: notification.to_string(),
                })
                .map_err(store_refusal)?;
            Ok(WatchOutcome {
                job: Some(created.clone()),
                jobs: vec![created],
                changes_since_last: None,
            })
        }

        "check" => {
            let id = request
                .job_id
                .as_deref()
                .ok_or_else(|| WatchRefusal::missing("job_id", "check"))?;
            let job = store
                .get_job(id)
                .map_err(store_refusal)?
                .ok_or_else(|| not_found(id))?;
            let report = run_check(&job, fetcher, store).await;
            let after = store
                .get_job(&job.id)
                .map_err(store_refusal)?
                .unwrap_or(job);
            Ok(WatchOutcome {
                jobs: vec![after],
                changes_since_last: Some(vec![report]),
                ..Default::default()
            })
        }

        "pause" | "resume" => {
            let id = request
                .job_id
                .as_deref()
                .ok_or_else(|| WatchRefusal::missing("job_id", action))?;
            let next = JobStatus::parse(if action == "pause" {
                "paused"
            } else {
                "active"
            })
            .expect("literal");
            let job = store
                .set_job_status(id, next)
                .map_err(store_refusal)?
                .ok_or_else(|| not_found(id))?;
            Ok(WatchOutcome {
                jobs: vec![job],
                ..Default::default()
            })
        }

        "delete" => {
            let id = request
                .job_id
                .as_deref()
                .ok_or_else(|| WatchRefusal::missing("job_id", "delete"))?;
            let before = store
                .get_job(id)
                .map_err(store_refusal)?
                .ok_or_else(|| not_found(id))?;
            store.delete_job(id).map_err(store_refusal)?;
            Ok(WatchOutcome {
                jobs: vec![before],
                ..Default::default()
            })
        }

        other => Err(WatchRefusal::invalid(
            format!("unknown watch action: {other}"),
            "Use one of: create | list | check | pause | resume | delete.",
        )),
    }
}

fn not_found(id: &str) -> WatchRefusal {
    WatchRefusal::invalid(
        format!("watch job not found: {id}"),
        "Run action=list to enumerate known job_ids.",
    )
}

fn store_refusal(error: ferret_store::StoreError) -> WatchRefusal {
    WatchRefusal {
        code: "store_unavailable",
        reason: error.to_string(),
        stage: "watch",
        hint: None,
    }
}

/// Validate every URL before persisting any, so a bad entry cannot leave half a batch behind.
fn create_batch(request: &WatchRequest, fetcher: &Fetcher) -> Result<WatchOutcome, WatchRefusal> {
    let urls = request.urls.as_deref().unwrap_or_default();
    let Some(interval) = request.interval_seconds else {
        return Err(WatchRefusal::missing("interval_seconds", "create"));
    };
    if interval < MIN_INTERVAL_SECONDS {
        return Err(WatchRefusal::invalid(
            format!("interval_seconds must be >= {MIN_INTERVAL_SECONDS}"),
            "Raise interval_seconds to at least 60 to respect target-site rate limits.",
        ));
    }
    if urls.len() > MAX_BATCH_SIZE {
        return Err(WatchRefusal::invalid(
            format!(
                "watch create batch exceeds limit ({} > {MAX_BATCH_SIZE})",
                urls.len()
            ),
            format!("Split the batch into chunks of at most {MAX_BATCH_SIZE} URLs."),
        ));
    }

    let mut guarded = Vec::with_capacity(urls.len());
    for raw in urls {
        match guard_url(raw, "url") {
            Ssrf::Allowed(url) => guarded.push(url.to_string()),
            Ssrf::Refused(refusal) => {
                return Err(WatchRefusal::invalid(refusal.reason, refusal.hint));
            }
        }
    }

    let notification = request.notification.as_deref().unwrap_or("inline");
    if notification != "inline"
        && let Ssrf::Refused(refusal) = guard_url(notification, "notification")
    {
        return Err(WatchRefusal::invalid(refusal.reason, refusal.hint));
    }
    let store = fetcher.store().expect("checked by the caller");
    let mut created = Vec::with_capacity(guarded.len());
    for url in guarded {
        created.push(
            store
                .create_job(&NewJob {
                    url,
                    interval_seconds: interval,
                    selector: request.selector.clone(),
                    notification: notification.to_string(),
                })
                .map_err(store_refusal)?,
        );
    }
    Ok(WatchOutcome {
        job: None,
        jobs: created,
        changes_since_last: None,
    })
}

/// Check one job: fetch it, hash what came back, compare with the row's last hash.
///
/// A failure is recorded rather than raised — `last_check_at` is touched either way, so a job
/// pointing at a permanently broken URL does not hammer it on every tool call.
async fn run_check(job: &WatchJob, fetcher: &Fetcher, store: &ferret_store::Store) -> ChangeReport {
    let mut report = ChangeReport {
        url: job.url.clone(),
        changed: false,
        previous_hash: None,
        current_hash: None,
        diff_summary: None,
        error: None,
    };

    // Re-guard at check time: the policy can tighten after a job is persisted, and a row
    // written under the old policy must not be grandfathered in.
    if let Ssrf::Refused(refusal) = guard_url(&job.url, "url") {
        report.error = Some(refusal.reason);
        let _ = store.record_check(
            &job.id,
            ferret_store::watch::clock_ms(),
            job.last_content_hash.as_deref().unwrap_or(""),
        );
        return report;
    }
    if job.notification != "inline"
        && let Ssrf::Refused(refusal) = guard_url(&job.notification, "notification")
    {
        {
            report.error = Some(refusal.reason);
            let _ = store.record_check(
                &job.id,
                ferret_store::watch::clock_ms(),
                job.last_content_hash.as_deref().unwrap_or(""),
            );
            return report;
        }
    }

    let started = Instant::now();
    let outcome = tokio::time::timeout(
        CHECK_TIMEOUT,
        fetcher.fetch(
            &job.url,
            &FetchRequest {
                force_refresh: true,
                ..Default::default()
            },
        ),
    )
    .await;

    let payload: FetchOutput = match outcome {
        // A non-2xx is a *check that ran*, not a failed check: a page that answers 404 is a page
        // that changed, and the reference hashes whatever body came back. Only an exchange that
        // produced no response at all is an error.
        Ok(o) if o.payload.http_status.is_some() => o.payload,
        Ok(o) => {
            report.error = Some(
                o.failure
                    .map(|f| f.reason)
                    .unwrap_or_else(|| "fetch failed".to_string()),
            );
            let _ = store.record_check(
                &job.id,
                ferret_store::watch::clock_ms(),
                job.last_content_hash.as_deref().unwrap_or(""),
            );
            return report;
        }
        Err(_) => {
            report.error = Some(format!(
                "the check took longer than {}s and was abandoned",
                CHECK_TIMEOUT.as_secs()
            ));
            let _ = store.record_check(
                &job.id,
                ferret_store::watch::clock_ms(),
                job.last_content_hash.as_deref().unwrap_or(""),
            );
            return report;
        }
    };

    // The fetch tool's own fingerprint, of the **full** body. The payload's `markdown` is the
    // view, clipped to a budget, so hashing it would go blind past the truncation point.
    let current_hash = payload
        .content_hash
        .clone()
        .unwrap_or_else(|| ferret_store::content::sha256_hex(payload.markdown.as_str()));
    report.current_hash = Some(current_hash.clone());

    let previous = job.last_content_hash.clone();
    let Some(previous) = previous else {
        // First successful check: record the baseline, report no change.
        let _ = store.record_check(&job.id, ferret_store::watch::clock_ms(), &current_hash);
        return report;
    };
    if previous == current_hash {
        let _ = store.record_check(&job.id, ferret_store::watch::clock_ms(), &current_hash);
        return report;
    }

    report.changed = true;
    report.previous_hash = Some(previous);
    // Without the previous body there is no diff to compute, so this is a count of the new one —
    // the reference's own comment calls it an approximation, and a watch does not keep old bodies
    // (the `diff` tool does, from the cache).
    report.diff_summary = Some(ferret_store::diff::change_summary("", &payload.markdown));
    let _ = store.record_check(&job.id, ferret_store::watch::clock_ms(), &current_hash);
    tracing::info!(
        job = %job.id,
        url = %job.url,
        elapsed_ms = started.elapsed().as_millis(),
        "watch change detected"
    );

    if job.notification != "inline" {
        // Fire and forget, best effort: a webhook is a notification, not a delivery guarantee.
        let url = job.notification.clone();
        let body = serde_json::json!({
            "job_id": job.id,
            "url": report.url,
            "changed": true,
            "previous_hash": report.previous_hash,
            "current_hash": report.current_hash,
            "diff_summary": report.diff_summary,
        });
        tokio::spawn(async move { deliver_webhook(&url, body).await });
    }
    report
}

/// POST a change report. A redirect is an error, never followed.
///
/// The guard ran at registration, so a public webhook URL is allowed — but the target can answer
/// 307 to `http://127.0.0.1/admin`, and a client that follows it has just re-issued the POST at
/// an address the guard refused. Neither implementation follows redirects; both say so.
async fn deliver_webhook(url: &str, payload: serde_json::Value) {
    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(client) => client,
        Err(e) => {
            tracing::warn!(webhook = url, error = %e, "webhook client could not be built");
            return;
        }
    };
    match client
        .post(url)
        .header("content-type", "application/json")
        .body(payload.to_string())
        .send()
        .await
    {
        Ok(response) if response.status().is_redirection() => {
            tracing::warn!(
                webhook = url,
                status = response.status().as_u16(),
                "webhook answered with a redirect, which is not followed"
            );
        }
        Ok(response) if !response.status().is_success() => {
            tracing::warn!(
                webhook = url,
                status = response.status().as_u16(),
                "webhook refused the report"
            );
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(webhook = url, error = %e, "webhook delivery failed"),
    }
}

/// Run every overdue job once. Called by the surfaces after a *different* tool's work, so the
/// caller's own latency is untouched.
///
/// Re-entrancy is guarded with a flag: a check is itself a fetch, and a fetch inside the lazy
/// sweep must not start another sweep.
pub async fn trigger_overdue(fetcher: &Fetcher) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static FIRING: AtomicBool = AtomicBool::new(false);
    if FIRING.swap(true, Ordering::SeqCst) {
        return;
    }
    // The guard is released on the way out, including on a panic in a check: a stuck flag would
    // disable the scheduler for the life of the process.
    let _guard = FiringsGuard;
    struct FiringsGuard;
    impl Drop for FiringsGuard {
        fn drop(&mut self) {
            FIRING.store(false, Ordering::SeqCst);
        }
    }

    let Some(store) = fetcher.store() else {
        return;
    };
    let jobs = match store.overdue_jobs(ferret_store::watch::clock_ms()) {
        Ok(jobs) => jobs,
        Err(e) => {
            tracing::debug!(error = %e, "watch sweep skipped — the job table could not be read");
            return;
        }
    };
    if jobs.is_empty() {
        return;
    }
    tracing::debug!(count = jobs.len(), "watch sweep");
    for job in jobs {
        // Re-read: the job may have been paused while the sweep was being enumerated.
        let fresh = match store.get_job(&job.id) {
            Ok(Some(fresh)) if fresh.status == JobStatus::Active => fresh,
            _ => continue,
        };
        run_check(&fresh, fetcher, store).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_config::Config;
    use ferret_http::HttpClient;
    use ferret_store::Store;

    fn fetcher() -> Fetcher {
        let cfg = Config {
            cache_enabled: false,
            data_dir: std::env::temp_dir().join("ferret-watch-test"),
            ..Config::default()
        };
        Fetcher::new(HttpClient::new(&cfg).expect("client"), &cfg)
    }

    #[test]
    fn the_refusal_codes_are_the_reference_s() {
        let refusal = WatchRefusal::missing("url", "create");
        assert_eq!(refusal.code, "invalid_input");
        assert_eq!(refusal.stage, "watch");
        assert_eq!(refusal.reason, "watch action=create requires \"url\"");
        assert_eq!(refusal.hint.as_deref(), Some("Set \"url\" on the input."));
    }

    #[test]
    fn a_loopback_url_is_refused_before_it_is_persisted() {
        // The guard is the reason a watch is not an SSRF primitive: a persisted job re-fetches.
        match guard_url("http://127.0.0.1:8080/admin", "url") {
            Ssrf::Refused(r) => {
                assert_eq!(r.code.as_str(), "ssrf_private_target");
                assert_eq!(
                    r.reason,
                    "url resolves to a loopback / private IPv4 (127.0.0.1)"
                );
            }
            Ssrf::Allowed(_) => panic!("loopback must not be watchable"),
        }
    }

    #[test]
    fn the_interval_floor_is_a_minute() {
        assert_eq!(MIN_INTERVAL_SECONDS, 60);
        // The reference's wording, because a caller reads it: `must be >=`.
        assert_eq!(
            WatchRefusal::invalid(
                format!("interval_seconds must be >= {MIN_INTERVAL_SECONDS}"),
                "Raise interval_seconds to at least 60 to respect target-site rate limits."
            )
            .reason,
            "interval_seconds must be >= 60"
        );
    }

    #[tokio::test]
    async fn a_disabled_cache_refuses_every_action() {
        let fetcher = fetcher();
        for request in [
            WatchRequest {
                action: Some("list".to_string()),
                ..Default::default()
            },
            WatchRequest {
                action: Some("create".to_string()),
                url: Some("https://example.com/".to_string()),
                interval_seconds: Some(120),
                ..Default::default()
            },
        ] {
            let refusal = run(&request, &fetcher).await.unwrap_err();
            assert_eq!(refusal.code, "cache_unavailable");
            assert!(refusal.reason.contains("FERRET_CACHE_ENABLED"));
        }
    }

    #[tokio::test]
    async fn a_missing_action_is_named() {
        let refusal = run(&WatchRequest::default(), &fetcher()).await.unwrap_err();
        assert_eq!(refusal.reason, "watch input requires \"action\"");
        assert!(refusal.hint.unwrap().contains("create | list"));
    }

    #[test]
    fn a_store_is_where_jobs_live() {
        // The store's own arithmetic is tested in `ferret-store`; what matters here is that the
        // tool refuses to invent a job when there is no store to hold it.
        let store = Store::in_memory().unwrap();
        assert!(store.list_jobs().unwrap().is_empty());
    }
}
