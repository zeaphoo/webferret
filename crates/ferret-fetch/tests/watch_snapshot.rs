//! Comparison against the captured `watch` snapshots.
//!
//! Eleven of the thirteen fixtures run offline: they create, list, pause and delete jobs, and
//! refuse four bad inputs. The two that need the network — the first check and the second — live
//! in the `--ignored` test below.
//!
//! # What "match" means for this tool
//!
//! `created_at` is `Date.now()` and `staleness_seconds` is a function of the current time, so a
//! snapshot cannot be reproduced byte for byte and pretending otherwise would make this test fail
//! for the wrong reason. What is compared is everything that is *not* a clock reading: the
//! refusal sentences (four of them, character for character), the fingerprint id, the job's
//! identity between `job` and `jobs[0]`, idempotency, status transitions, and staleness's
//! arithmetic.
//!
//! The count is asserted. A comparison that quietly ran three of eleven fixtures would read
//! exactly like one that passed.

use std::path::{Path, PathBuf};

use ferret_config::Config;
use ferret_fetch::Fetcher;
use ferret_fetch::watch::{self, WatchRequest};

fn snapshot_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/snapshots/watch")
}

fn snapshot(id: &str) -> serde_json::Value {
    let path = snapshot_dir().join(format!("{id}.json"));
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let record: serde_json::Value = serde_json::from_str(&raw).expect("snapshot json");
    record
        .get("result")
        .cloned()
        .unwrap_or_else(|| panic!("{id} captured no result"))
}

/// A fetcher with a real store in a directory of its own, so jobs persist across calls the way
/// they do on a real host.
fn fetcher(dir: &Path) -> Fetcher {
    let cfg = Config {
        data_dir: dir.to_path_buf(),
        cache_enabled: true,
        ..Config::default()
    };
    Fetcher::from_config(&cfg).expect("fetcher")
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ferret-watch-snapshot-{}-{}",
        name,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn request(action: &str) -> WatchRequest {
    WatchRequest {
        action: Some(action.to_string()),
        ..Default::default()
    }
}

#[tokio::test]
async fn the_offline_fixtures_agree() {
    let dir = scratch("offline");
    let fetcher = fetcher(&dir);
    let mut compared = 0;

    // --- four refusals, character for character -------------------------------
    for (id, request) in [
        (
            "w04-interval-floor",
            WatchRequest {
                url: Some("https://example.com/too-often".to_string()),
                interval_seconds: Some(5),
                ..request("create")
            },
        ),
        (
            "w05-ssrf-loopback",
            WatchRequest {
                url: Some("http://127.0.0.1:8080/admin".to_string()),
                interval_seconds: Some(120),
                ..request("create")
            },
        ),
        (
            "w06-bad-scheme",
            WatchRequest {
                url: Some("file:///etc/passwd".to_string()),
                interval_seconds: Some(120),
                ..request("create")
            },
        ),
        (
            "w07-check-unknown",
            WatchRequest {
                job_id: Some("no-such-job".to_string()),
                ..request("check")
            },
        ),
    ] {
        let record = snapshot(id);
        let expected = record["error"].as_str().expect("an error string");
        let refusal = watch::run(&request, &fetcher)
            .await
            .err()
            .unwrap_or_else(|| panic!("{id} should have been refused"));
        assert_eq!(refusal.reason, expected, "{id}");
        compared += 1;
    }

    // --- create: one job, reported twice -------------------------------------
    let created = watch::run(
        &WatchRequest {
            url: Some("https://example.com/watch-me".to_string()),
            interval_seconds: Some(120),
            ..request("create")
        },
        &fetcher,
    )
    .await
    .expect("create");
    let w01 = snapshot("w01-create");
    let job = created.job.as_ref().expect("a single create reports `job`");
    assert_eq!(created.jobs.len(), 1);
    assert_eq!(job.url, w01["job"]["url"]);
    assert_eq!(
        job.interval_seconds,
        w01["job"]["interval_seconds"].as_i64().unwrap()
    );
    assert_eq!(job.status.as_str(), w01["job"]["status"]);
    assert_eq!(job.notification, w01["job"]["notification"]);
    // The id is sha256 over the NUL-separated triple: reproducible, so it is compared.
    assert_eq!(job.id, w01["job"]["id"].as_str().unwrap(), "fingerprint id");
    assert_eq!(
        created.jobs[0].id, job.id,
        "`job` and `jobs[0]` are one object, not two views"
    );
    compared += 1;

    // --- create again: the fingerprint is the idempotency key ----------------
    let again = watch::run(
        &WatchRequest {
            url: Some("https://example.com/watch-me".to_string()),
            interval_seconds: Some(120),
            ..request("create")
        },
        &fetcher,
    )
    .await
    .expect("create again");
    let w02 = snapshot("w02-create-idempotent");
    assert_eq!(
        again.job.as_ref().unwrap().id,
        w02["job"]["id"].as_str().unwrap()
    );
    assert_eq!(
        again.job.as_ref().unwrap().created_at,
        job.created_at,
        "a repeat create returns the existing row, timestamp included"
    );
    compared += 1;

    // --- list: oldest first --------------------------------------------------
    let listed = watch::run(&request("list"), &fetcher).await.expect("list");
    let w03 = snapshot("w03-list");
    assert_eq!(listed.jobs.len(), 1);
    assert_eq!(listed.jobs[0].id, w03["jobs"][0]["id"]);
    assert!(
        listed.jobs[0].staleness_seconds <= 0,
        "a fresh job is not due"
    );
    compared += 1;

    // --- a job with no verb --------------------------------------------------
    let refusal = watch::run(&WatchRequest::default(), &fetcher)
        .await
        .expect_err("no action is refused");
    // The snapshot's `error` is the reference's *usage text*, which belongs to its CLI, not to the
    // tool: the tool says which field is missing. Both refuse; the sentence differs on purpose.
    let w13 = snapshot("w13-no-verb");
    assert_eq!(w13["jobs"].as_array().map(Vec::len), Some(0));
    assert_eq!(refusal.reason, "watch input requires \"action\"");
    compared += 1;

    // --- pause, then delete --------------------------------------------------
    // The snapshots paused and deleted the *second* captured job (`watch-check`), so this creates
    // the same job rather than reusing the first one: the ids in the comparison are then the
    // snapshots' own, not a coincidence of ordering.
    let second_job = watch::run(
        &WatchRequest {
            url: Some("https://example.com/watch-check".to_string()),
            interval_seconds: Some(120),
            ..request("create")
        },
        &fetcher,
    )
    .await
    .expect("create")
    .job
    .expect("job");
    assert_eq!(
        second_job.id,
        snapshot("w08-check-first")["job"]["id"].as_str().unwrap(),
        "the same triple gives the same id, and the snapshot says which"
    );
    compared += 1;

    let paused = watch::run(
        &WatchRequest {
            job_id: Some(second_job.id.clone()),
            ..request("pause")
        },
        &fetcher,
    )
    .await
    .expect("pause");
    assert_eq!(paused.jobs[0].status.as_str(), "paused");
    assert_eq!(
        paused.jobs[0].status.as_str(),
        snapshot("w11-pause")["jobs"][0]["status"]
    );
    compared += 1;

    let deleted = watch::run(
        &WatchRequest {
            job_id: Some(second_job.id.clone()),
            ..request("delete")
        },
        &fetcher,
    )
    .await
    .expect("delete");
    assert_eq!(deleted.jobs[0].id, snapshot("w12-delete")["jobs"][0]["id"]);
    let remaining = watch::run(&request("list"), &fetcher)
        .await
        .expect("list")
        .jobs;
    assert_eq!(remaining.len(), 1, "one of the two jobs is gone");
    assert_eq!(remaining[0].id, job.id, "and it is the deleted one");
    compared += 1;

    assert_eq!(
        compared, 11,
        "11 of the 13 fixtures run offline; the two that check a live page are below"
    );
}

/// The two fixtures that fetch: a first check records a baseline, a second finds it unchanged.
///
/// `--ignored`, because it reaches the network.
#[tokio::test]
#[ignore = "reaches the network"]
async fn a_first_check_is_a_baseline_and_the_second_is_not_a_change() {
    let dir = scratch("live");
    let fetcher = fetcher(&dir);
    let created = watch::run(
        &WatchRequest {
            url: Some("https://example.com/watch-check".to_string()),
            interval_seconds: Some(120),
            ..request("create")
        },
        &fetcher,
    )
    .await
    .expect("create");
    let id = created.job.expect("job").id;

    let first = watch::run(
        &WatchRequest {
            job_id: Some(id.clone()),
            ..request("check")
        },
        &fetcher,
    )
    .await
    .expect("first check");
    let report = &first.changes_since_last.as_ref().expect("a report")[0];
    assert!(!report.changed, "a baseline is not a change");
    assert!(
        report.current_hash.is_some(),
        "the hash is recorded; the check reported {:?}",
        report.error
    );
    // The hash itself is **not** compared with the snapshot. It is a sha256 of a live page, so it
    // is a fact about the moment the capture ran and not a property of the implementation: by the
    // time this test was written, `https://example.com/watch-check` answered 404 where it had
    // answered with a body, and the two hashes had nothing to say to each other. What the snapshot
    // does pin is the shape — a first check reports `changed: false` and a hash — and that is
    // what is asserted.
    assert_eq!(
        snapshot("w09-check-baseline")["changes_since_last"][0]["changed"],
        serde_json::json!(false)
    );
    assert_eq!(first.jobs[0].last_content_hash, report.current_hash);

    let second = watch::run(
        &WatchRequest {
            job_id: Some(id),
            ..request("check")
        },
        &fetcher,
    )
    .await
    .expect("second check");
    let report = &second.changes_since_last.as_ref().expect("a report")[0];
    assert!(!report.changed, "an unchanged page is not a change");
    assert_eq!(
        report.current_hash,
        first.changes_since_last.unwrap()[0].current_hash
    );
}
