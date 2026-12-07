//! The `watch` tool: a URL, an interval, and a check that runs when someone asks.
//!
//! Behaviour is specified in `docs/spec/watch.md`; the thirteen captures under `testdata/snapshots/watch/`
//! pin it, eleven of them without a network.
//!
//! # Lazy execution, said out loud
//!
//! There is no daemon. A check runs when a caller asks for it, or when *any other tool call* notices
//! the job is overdue. The consequence belongs on the wire rather than in a comment: a one-shot
//! process has no scheduler, so a job created there does not fire until something stays running.
//! Every mutating reply therefore carries a `notice` — a write that silently does nothing looks
//! exactly like a write that worked.
//!
//! # Re-fetching is a write, so the old hash is read first
//!
//! The fetch path stores what it read. The job's previous hash is therefore taken from the row
//! *before* the check fetches, not after: comparing afterwards would compare a page with itself and
//! report "unchanged" forever. A change detector whose only failure mode is always saying
//! "unchanged" is the worst failure mode there is.

use std::time::Duration;

use ferret_core::fetch::FetchOutput;
use ferret_store::{JobStatus, NewJob, WatchJob, watch::clock_ms};

use crate::ssrf::{Ssrf, guard_url};
use crate::{FetchRequest, Fetcher};

/// A minute. Below this a watch is a scraper on a schedule, and the target's rate limits are the
/// reason the floor exists.
pub const MIN_INTERVAL_SECONDS: i64 = 60;

/// Batch cap. Every entry costs an SSRF check and an INSERT, so an unbounded list is one call that
/// writes a hundred thousand rows.
pub const MAX_BATCH_SIZE: usize = 1000;

/// How long one check may take before it is abandoned.
///
/// A watch is a background chore, so a hung target must not hang the tool call that triggered it.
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
    /// Set by a single-URL create. A batch create leaves it empty.
    pub job: Option<WatchJob>,
    pub jobs: Vec<WatchJob>,
    pub changes_since_last: Option<Vec<ChangeReport>>,
}

/// A refusal, in the `{error, error_reason, stage, hint?}` shape every surface renders.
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

/// The caveat every mutation carries, naming this build's own long-lived transport.
pub fn scheduler_caveat() -> &'static str {
    "jobs run while `ferret mcp` (or a long-lived agent session) is active"
}

/// The six verbs, parsed.
///
/// Parsing before dispatch rather than matching on `&str` with a catch-all: an unknown verb then
/// fails once, in one place, with the list of verbs, instead of falling out of a `_ =>` arm at the
/// bottom of a long match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Create,
    List,
    Check,
    Pause,
    Resume,
    Delete,
}

impl Action {
    fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "create" => Some(Self::Create),
            "list" => Some(Self::List),
            "check" => Some(Self::Check),
            "pause" => Some(Self::Pause),
            "resume" => Some(Self::Resume),
            "delete" => Some(Self::Delete),
            _ => None,
        }
    }
}

impl WatchRequest {
    pub fn action(&self) -> Option<&str> {
        self.action.as_deref()
    }
}

/// Run one request.
pub async fn run(request: &WatchRequest, fetcher: &Fetcher) -> Result<WatchOutcome, WatchRefusal> {
    let raw = request.action().ok_or_else(|| {
        WatchRefusal::invalid(
            "watch input requires \"action\"",
            "Set \"action\" to create | list | check | pause | resume | delete.",
        )
    })?;
    let action = Action::parse(raw).ok_or_else(|| {
        WatchRefusal::invalid(
            format!("unknown watch action: {raw}"),
            "Use one of: create | list | check | pause | resume | delete.",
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
        Action::List => Ok(WatchOutcome {
            jobs: store.list_jobs().map_err(store_refusal)?,
            ..Default::default()
        }),

        Action::Create => create(request, fetcher),

        Action::Check => {
            let id = require_job_id(request, "check")?;
            let job = store
                .get_job(&id)
                .map_err(store_refusal)?
                .ok_or_else(|| not_found(&id))?;
            let report = check_and_record(&job, fetcher).await;
            // Re-read so the caller sees the row a check just stamped, not the one it started from.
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

        Action::Pause | Action::Resume => {
            let verb = if action == Action::Pause {
                "pause"
            } else {
                "resume"
            };
            let id = require_job_id(request, verb)?;
            let next = if action == Action::Pause {
                JobStatus::Paused
            } else {
                JobStatus::Active
            };
            let job = store
                .set_job_status(&id, next)
                .map_err(store_refusal)?
                .ok_or_else(|| not_found(&id))?;
            Ok(WatchOutcome {
                jobs: vec![job],
                ..Default::default()
            })
        }

        Action::Delete => {
            let id = require_job_id(request, "delete")?;
            // The reply names the job that was removed: a caller needs to see what it deleted, and
            // an empty list would be indistinguishable from "there was nothing there".
            let removed = store
                .get_job(&id)
                .map_err(store_refusal)?
                .ok_or_else(|| not_found(&id))?;
            store.delete_job(&id).map_err(store_refusal)?;
            Ok(WatchOutcome {
                jobs: vec![removed],
                ..Default::default()
            })
        }
    }
}

fn require_job_id(request: &WatchRequest, action: &str) -> Result<String, WatchRefusal> {
    request
        .job_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .ok_or_else(|| WatchRefusal::missing("job_id", action))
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

/// Create one job, or one per URL in a batch.
fn create(request: &WatchRequest, fetcher: &Fetcher) -> Result<WatchOutcome, WatchRefusal> {
    let single = request.url.as_deref().filter(|u| !u.is_empty());
    let batch = request.urls.as_deref().filter(|u| !u.is_empty());

    // Passing both is ambiguous about whether the caller wants one job or several, and guessing
    // would silently drop half the request.
    if single.is_some() && batch.is_some() {
        return Err(WatchRefusal::invalid(
            "watch create accepts either \"url\" (single) or \"urls\" (batch), not both",
            "Drop one of the fields — single URL → use \"url\" and read `job` from the response; \
             multiple → use \"urls\" and read `jobs`.",
        ));
    }
    let Some(single) = single else {
        let Some(urls) = batch else {
            return Err(WatchRefusal::missing("url", "create"));
        };
        return create_batch(request, urls, fetcher);
    };

    let interval = checked_interval(request)?;
    let notification = checked_notification(request)?;
    let url = checked_url(single)?;

    let store = fetcher.store().expect("the caller checked for a store");
    let created = store
        .create_job(&NewJob {
            url,
            interval_seconds: interval,
            selector: request.selector.clone(),
            notification,
        })
        .map_err(store_refusal)?;
    // `job` and `jobs` carry the same object: a single create answers both the "what did I just
    // make" and the "what do I have" question, and the captures show them identical.
    Ok(WatchOutcome {
        job: Some(created.clone()),
        jobs: vec![created],
        changes_since_last: None,
    })
}

fn create_batch(
    request: &WatchRequest,
    urls: &[String],
    fetcher: &Fetcher,
) -> Result<WatchOutcome, WatchRefusal> {
    let interval = checked_interval(request)?;
    if urls.len() > MAX_BATCH_SIZE {
        return Err(WatchRefusal::invalid(
            format!(
                "watch create batch exceeds limit ({} > {MAX_BATCH_SIZE})",
                urls.len()
            ),
            format!("Split the batch into chunks of at most {MAX_BATCH_SIZE} URLs."),
        ));
    }
    let notification = checked_notification(request)?;

    // Every URL is validated before any row is written, so a bad entry in the middle of a batch
    // cannot leave half of it behind.
    let mut guarded = Vec::with_capacity(urls.len());
    for raw in urls {
        guarded.push(checked_url(raw)?);
    }

    let store = fetcher.store().expect("the caller checked for a store");
    let mut created = Vec::with_capacity(guarded.len());
    for url in guarded {
        created.push(
            store
                .create_job(&NewJob {
                    url,
                    interval_seconds: interval,
                    selector: request.selector.clone(),
                    notification: notification.clone(),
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

fn checked_interval(request: &WatchRequest) -> Result<i64, WatchRefusal> {
    let Some(interval) = request.interval_seconds else {
        return Err(WatchRefusal::missing("interval_seconds", "create"));
    };
    if interval < MIN_INTERVAL_SECONDS {
        // A refusal rather than a clamp: a caller who asked for five seconds should learn the floor
        // is sixty, not silently receive a check per minute for a job it believes is frequent.
        return Err(WatchRefusal::invalid(
            format!("interval_seconds must be >= {MIN_INTERVAL_SECONDS}"),
            "Raise interval_seconds to at least 60 to respect target-site rate limits.",
        ));
    }
    Ok(interval)
}

fn checked_notification(request: &WatchRequest) -> Result<String, WatchRefusal> {
    let notification = request.notification.as_deref().unwrap_or("inline");
    if notification != "inline"
        && let Ssrf::Refused(refusal) = guard_url(notification, "notification")
    {
        return Err(WatchRefusal::invalid(refusal.reason, refusal.hint));
    }
    Ok(notification.to_string())
}

fn checked_url(raw: &str) -> Result<String, WatchRefusal> {
    match guard_url(raw, "url") {
        Ssrf::Allowed(url) => Ok(url.to_string()),
        Ssrf::Refused(refusal) => Err(WatchRefusal::invalid(refusal.reason, refusal.hint)),
    }
}

// ---------------------------------------------------------------- checking

/// Run one check and stamp the row with the result.
///
/// The three ways a check can fail to produce a body — a guard refusal, a dead transport, a timeout
/// — all do the same thing, so they share one exit: report the reason and advance `last_check_at`
/// with the previous hash unchanged. That is why the old code had the same five lines three times.
async fn check_and_record(job: &WatchJob, fetcher: &Fetcher) -> ChangeReport {
    let store = fetcher.store().expect("the caller checked for a store");
    let started_at = clock_ms();
    let previous = job.last_content_hash.clone();

    let fail = |reason: String, report: &mut ChangeReport| {
        report.error = Some(reason);
        // Advance the clock even on failure: an interval measured from the last *success* would
        // hammer exactly the target that is struggling.
        let _ = store.record_check(&job.id, started_at, previous.as_deref().unwrap_or(""));
    };

    let mut report = ChangeReport {
        url: job.url.clone(),
        changed: false,
        previous_hash: None,
        current_hash: None,
        diff_summary: None,
        error: None,
    };

    // Re-guard at check time: the policy can tighten after a row is written, and a job persisted
    // under a looser policy must not be grandfathered into the stricter one.
    if let Ssrf::Refused(refusal) = guard_url(&job.url, "url") {
        fail(refusal.reason, &mut report);
        return report;
    }
    if job.notification != "inline"
        && let Ssrf::Refused(refusal) = guard_url(&job.notification, "notification")
    {
        fail(refusal.reason, &mut report);
        return report;
    }

    let fetched = tokio::time::timeout(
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

    let outcome = match fetched {
        // A response with a status is a check that **ran**, whatever the status was. A page that
        // now answers 404 is a page that changed, and it is the single most important thing a watch
        // can report; only an exchange that produced no response is a failed check.
        Ok(outcome) if outcome.payload.http_status.is_some() => outcome,
        Ok(outcome) => {
            fail(
                outcome
                    .failure
                    .map(|f| f.reason)
                    .unwrap_or_else(|| "fetch failed".to_string()),
                &mut report,
            );
            return report;
        }
        Err(_) => {
            fail(
                format!(
                    "the check took longer than {}s and was abandoned",
                    CHECK_TIMEOUT.as_secs()
                ),
                &mut report,
            );
            return report;
        }
    };
    let payload: &FetchOutput = &outcome.payload;

    // A selector scopes the check to one subtree. Without one, the fingerprint is of the
    // **full** body, not of the view: `markdown` is clipped to a budget, so hashing it would go
    // blind past the truncation point and stop noticing changes there.
    let scoped = match job.selector.as_deref() {
        Some(selector) if !selector.trim().is_empty() => match outcome.raw_html.as_deref() {
            Some(html) => match selector_text(html, selector) {
                Ok(text) => Some(text),
                Err(reason) => {
                    fail(reason, &mut report);
                    return report;
                }
            },
            // A read that produced no markup cannot answer a CSS selector, and hashing the
            // whole body instead would silently widen what the caller asked to watch.
            None => {
                fail(
                    "the page was read without its markup, so the selector could not be applied"
                        .to_string(),
                    &mut report,
                );
                return report;
            }
        },
        _ => None,
    };
    let body = scoped.as_deref().unwrap_or(&payload.markdown);
    let current = match &scoped {
        Some(text) => ferret_store::content::sha256_hex(text),
        None => payload
            .content_hash
            .clone()
            .unwrap_or_else(|| ferret_store::content::sha256_hex(&payload.markdown)),
    };
    report.current_hash = Some(current.clone());

    let verdict = compare(previous.as_deref(), &current, body);
    report.changed = verdict.changed;
    report.previous_hash = verdict.previous.map(str::to_string);
    report.diff_summary = verdict.diff_summary;

    let _ = store.record_check(&job.id, started_at, &current);

    if report.changed {
        tracing::info!(job = %job.id, url = %job.url, "watch change detected");
        if job.notification != "inline" {
            // Fire and forget: a notification is not a delivery guarantee, and a check that
            // succeeded should not be reported as failed because a webhook was down.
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
    }
    report
}

/// The text a CSS selector picks out of a page's markup.
///
/// All matches are joined with a newline in document order: a watch scoped to `.release-notes`
/// follows every matching block, not only the first. Whitespace is collapsed per match so
/// re-indentation alone is not a change.
///
/// An unparseable selector and a selector that matches nothing are both errors. The second is the
/// interesting one: hashing an empty view would report "unchanged" forever after a site renamed its
/// container, which is the failure mode a scoped watch exists to avoid.
pub fn selector_text(html: &str, selector: &str) -> Result<String, String> {
    let document = scraper::Html::parse_document(html);
    let parsed = scraper::Selector::parse(selector)
        .map_err(|e| format!("invalid watch selector {selector:?}: {e}"))?;
    let mut parts: Vec<String> = Vec::new();
    for element in document.select(&parsed) {
        let text = element
            .text()
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !text.is_empty() {
            parts.push(text);
        }
    }
    if parts.is_empty() {
        return Err(format!(
            "the watch selector {selector:?} matched nothing on this page"
        ));
    }
    Ok(parts.join("\n"))
}

/// What a pair of hashes means, with no I/O in it.
struct Verdict<'a> {
    changed: bool,
    previous: Option<&'a str>,
    diff_summary: Option<String>,
}

/// Compare the stored hash with the one just computed.
///
/// Three cases, and the first is the one that decides whether a watch is useful at all: a job with
/// **no** previous hash establishes a baseline and reports no change. The alternative — treating
/// "we had nothing, now we have something" as a change — fires a false alarm on every new job.
fn compare<'a>(previous: Option<&'a str>, current: &str, body: &str) -> Verdict<'a> {
    let Some(previous) = previous else {
        return Verdict {
            changed: false,
            previous: None,
            diff_summary: None,
        };
    };
    if previous == current {
        return Verdict {
            changed: false,
            previous: None,
            diff_summary: None,
        };
    }
    // The old body is not kept — a watch stores a hash, not a history; `diff` is the tool that
    // keeps bodies. So the summary describes the new text against nothing, which is an
    // approximation and is reported as one.
    Verdict {
        changed: true,
        previous: Some(previous),
        diff_summary: Some(ferret_store::diff::change_summary("", body)),
    }
}

/// POST a change report. A redirect is an error, never followed.
///
/// The guard ran at registration, so a public webhook URL is allowed — but the target can answer
/// `307` to `http://127.0.0.1/admin`, and a client that follows it has just re-issued the POST to an
/// address the guard refused.
async fn deliver_webhook(url: &str, payload: serde_json::Value) {
    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!(webhook = url, %error, "webhook client could not be built");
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
        Ok(response) if response.status().is_redirection() => tracing::warn!(
            webhook = url,
            status = response.status().as_u16(),
            "webhook answered with a redirect, which is not followed"
        ),
        Ok(response) if !response.status().is_success() => tracing::warn!(
            webhook = url,
            status = response.status().as_u16(),
            "webhook refused the report"
        ),
        Ok(_) => {}
        Err(error) => tracing::warn!(webhook = url, %error, "webhook delivery failed"),
    }
}

/// Run every overdue job once.
///
/// Called by the surfaces after a *different* tool's work, so the caller's own latency is untouched.
/// Re-entrancy is guarded because a check is itself a fetch, and a fetch must not start a sweep that
/// starts a fetch.
pub async fn trigger_overdue(fetcher: &Fetcher) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SWEEPING: AtomicBool = AtomicBool::new(false);

    let Some(store) = fetcher.store() else {
        return;
    };
    let now = clock_ms();
    let overdue = match store.overdue_jobs(now) {
        Ok(jobs) => jobs,
        Err(error) => {
            tracing::debug!(%error, "could not read overdue watch jobs");
            return;
        }
    };
    if overdue.is_empty() {
        return;
    }
    if SWEEPING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    // A guard object rather than a plain flag reset at the end: a panic inside a check would
    // otherwise leave the sweep disabled for the life of the process.
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            SWEEPING.store(false, Ordering::Release);
        }
    }
    let _reset = Reset;

    for job in overdue {
        let _ = check_and_record(&job, fetcher).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_six_verbs_parse_and_nothing_else_does() {
        for (raw, expected) in [
            ("create", Action::Create),
            ("list", Action::List),
            ("check", Action::Check),
            ("pause", Action::Pause),
            ("resume", Action::Resume),
            ("delete", Action::Delete),
            ("  LIST  ", Action::List),
        ] {
            assert_eq!(Action::parse(raw), Some(expected), "{raw}");
        }
        assert_eq!(Action::parse("run"), None);
        assert_eq!(Action::parse(""), None);
    }

    #[test]
    fn the_first_check_establishes_a_baseline_and_reports_no_change() {
        let verdict = compare(None, "abc", "some body");
        assert!(!verdict.changed, "a new job must not fire an alarm");
        assert_eq!(verdict.previous, None);
        assert_eq!(verdict.diff_summary, None);
    }

    #[test]
    fn an_unchanged_hash_is_unchanged() {
        let verdict = compare(Some("abc"), "abc", "some body");
        assert!(!verdict.changed);
        assert_eq!(verdict.previous, None, "nothing to report against");
    }

    #[test]
    fn a_selector_scopes_the_text_and_collapses_whitespace() {
        let html = r#"<html><body>
            <div class="release-notes"><h2>  v1.2  </h2><p>fixed
               a   bug</p></div>
            <div class="release-notes">v1.3 shipped</div>
            <div class="other">ignore me</div>
        </body></html>"#;
        let text = selector_text(html, ".release-notes").expect("two matches");
        assert_eq!(text, "v1.2 fixed a bug\nv1.3 shipped");
        assert!(!text.contains("ignore me"));
    }

    #[test]
    fn a_selector_that_matches_nothing_is_an_error_not_an_empty_view() {
        let html = "<html><body><div class='other'>x</div></body></html>";
        let error = selector_text(html, ".release-notes").unwrap_err();
        assert!(error.contains("matched nothing"), "{error}");
    }

    #[test]
    fn an_unparseable_selector_is_named_in_the_error() {
        let error = selector_text("<html><body><p>x</p></body></html>", "div[[").unwrap_err();
        assert!(error.contains("invalid watch selector"), "{error}");
    }

    #[test]
    fn a_changed_hash_reports_both_sides_and_a_summary() {
        let verdict = compare(Some("abc"), "def", "one\ntwo");
        assert!(verdict.changed);
        assert_eq!(verdict.previous, Some("abc"));
        let summary = verdict.diff_summary.expect("a summary");
        assert!(summary.contains("2 lines added"), "{summary}");
    }
}
