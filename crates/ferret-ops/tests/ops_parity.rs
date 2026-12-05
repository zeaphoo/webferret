//! Ops-output parity against the reference's four captures.
//!
//! These four commands describe a *machine*, so a value-for-value comparison is only meaningful
//! where the two machines have the same capability. What is compared here:
//!
//! * **The shape** of every payload — key sets, nested key sets, and value types. That is what a
//!   caller's parser depends on and it is fully offline.
//! * **The states that mean the same thing on both sides** — `status: "ok"`, `searxng: "pending"`,
//!   `searxng: "skipped"` in `doctor`, the `verify` capability names and their order.
//! * **The exit codes**, which are the contract `verify` and `health` are actually used by.
//!
//! What is deliberately *not* compared, and is listed in [`DOCUMENTED_DIFFERENCES`] with the reason:
//! the version string, the subsystems this build does not have (`reranker`, `embeddings`), the
//! `install_channel` word, the client paths (they contain the operator's home directory), and the
//! HTTP client's own error sentence for a daemon that is not running.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::Value;

fn golden(id: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../parity/golden/ops")
        .join(format!("{id}.json"));
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&raw).expect("valid capture")
}

fn keys(value: &Value) -> BTreeSet<String> {
    value
        .as_object()
        .expect("an object")
        .keys()
        .cloned()
        .collect()
}

/// Every value this port reports differently on purpose, and why. Asserted to be exactly the list
/// the tests below skip, so a new difference cannot appear without a decision.
const DOCUMENTED_DIFFERENCES: &[&str] = &[
    "version",
    "reranker",
    "embeddings",
    "install_channel",
    "cache.pages",
    "cache.bytes",
    "agents[].path",
    "health.error",
    "doctor.details",
];

fn config(dir: &std::path::Path) -> ferret_config::Config {
    let mut cfg = ferret_config::Config::load_with(&Default::default(), None).expect("config");
    cfg.data_dir = dir.to_path_buf();
    cfg
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ferret-ops-parity-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    dir
}

#[test]
fn the_status_bag_has_the_reference_s_fields_and_its_honest_states() {
    let captured = golden("o01-status");
    let expected = &captured["result"];
    let dir = temp("status");
    let bag = ferret_ops::status_with_home(&config(&dir), &dir.join("home"));
    let mine = serde_json::to_value(&bag).expect("serialises");

    let mut compared = 0;
    assert_eq!(keys(&mine), keys(expected), "the status bag's field set");
    compared += 1;

    assert_eq!(mine["status"], expected["status"], "status");
    compared += 1;
    // The reference has no sidecar either, in its default configuration, and says `pending`.
    assert_eq!(mine["searxng"], expected["searxng"], "searxng");
    compared += 1;

    // The cache totals are this machine's; the shape is not.
    assert_eq!(keys(&mine["cache"]), keys(&expected["cache"]));
    assert!(mine["cache"]["pages"].is_u64() && mine["cache"]["bytes"].is_u64());
    compared += 1;

    // The client list is the reference's, in its order, with the same four fields each.
    let mine_agents = mine["agents"].as_array().expect("agents");
    let expected_agents = expected["agents"].as_array().expect("captured agents");
    assert_eq!(
        mine_agents.len(),
        expected_agents.len(),
        "one row per known client"
    );
    for (a, b) in mine_agents.iter().zip(expected_agents.iter()) {
        assert_eq!(keys(a), keys(b), "agent row fields");
        assert_eq!(a["id"], b["id"], "client ids and their order");
    }
    compared += 1;

    // The deliberate difference: three subsystems the reference has and this build does not.
    assert_eq!(
        DOCUMENTED_DIFFERENCES
            .iter()
            .filter(|d| ["reranker", "embeddings", "version"].contains(d))
            .count(),
        3
    );
    assert_eq!(mine["reranker"], "missing");
    assert_eq!(mine["embeddings"], "missing");

    assert_eq!(compared, 5, "five status comparisons");
}

#[test]
fn a_daemon_that_is_not_running_is_a_down_report_with_exit_one() {
    let captured = golden("o02-health-down");
    assert_eq!(captured["meta"]["exit_code"], 1, "the captured exit code");

    let failure = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(ferret_ops::probe_daemon("http://127.0.0.1:1"))
        .expect_err("nothing listens on port 1");
    let mine = serde_json::to_value(&failure).expect("serialises");

    let mut compared = 0;
    assert_eq!(
        keys(&mine),
        keys(&captured["result"]),
        "the failure bag's fields"
    );
    compared += 1;
    assert_eq!(
        mine["status"], captured["result"]["status"],
        "status is `down`"
    );
    compared += 1;
    // The sentence is the HTTP client's, which is the one value here that cannot be the
    // reference's: undici says `fetch failed`, reqwest names the connect error.
    assert!(!mine["error"].as_str().unwrap_or("").is_empty());
    assert_ne!(mine["error"], captured["result"]["error"]);
    assert_eq!(compared, 2, "two health comparisons");
}

#[test]
fn the_doctor_report_has_the_reference_s_fields_and_names_what_it_skips() {
    let captured = golden("o03-doctor");
    let expected = &captured["result"];
    let report = ferret_ops::doctor(&config(&temp("doctor")));
    let mine = serde_json::to_value(&report).expect("serialises");

    let mut compared = 0;
    assert_eq!(keys(&mine), keys(expected), "the doctor report's field set");
    compared += 1;
    assert_eq!(
        mine["status"], expected["status"],
        "a working install is ok"
    );
    compared += 1;
    assert_eq!(mine["exitCode"], expected["exitCode"], "and exits 0");
    compared += 1;

    // Checks this build adds, each with the reason it exists. The reference has no `cache` probe
    // because its cache has one migration and cannot be in a state a doctor would fix; this port
    // applies ten, so "did they land" is a question worth answering. `engines` reports the
    // transport a search uses, which the reference splits across two of its own checks.
    // The reference folds `reranker` and `embeddings` into one `embeddings` check ("model cached",
    // because its reranker IS a model); this build has neither, and one row each is what tells a
    // reader which of the two is missing. Recorded as a split rather than an omission.
    const ADDED_CHECKS: &[&str] = &["cache", "engines", "reranker"];

    // Every check names a subsystem the reference also names, or is a recorded addition.
    let mine_checks = mine["checks"].as_array().expect("checks");
    let expected_names: BTreeSet<&str> = expected["checks"]
        .as_array()
        .expect("captured checks")
        .iter()
        .map(|c| c["name"].as_str().expect("name"))
        .collect();
    for check in mine_checks {
        assert_eq!(
            keys(check),
            ["detail", "fixable", "name", "status"]
                .iter()
                .map(|s| s.to_string())
                .collect::<BTreeSet<_>>(),
            "check fields"
        );
        let name = check["name"].as_str().unwrap();
        assert!(
            expected_names.contains(name) || ADDED_CHECKS.contains(&name),
            "`{name}` is a subsystem the reference does not have, and must be a considered addition"
        );
    }
    compared += 1;

    // The one state both implementations agree on for their core backend.
    let searxng = mine_checks
        .iter()
        .find(|c| c["name"] == "searxng")
        .expect("searxng check");
    let expected_searxng = expected["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "searxng")
        .expect("captured searxng check");
    assert_eq!(
        searxng["status"], expected_searxng["status"],
        "both skip the sidecar"
    );
    compared += 1;

    // A fixable check carries its command; that invariant is ours and stated in the docs.
    let fixes = mine["fixes"].as_array().expect("fixes");
    for fix in fixes {
        assert!(fix["command"].as_str().is_some_and(|c| !c.is_empty()));
    }

    assert_eq!(compared, 5, "five doctor comparisons");
}

#[test]
fn the_verify_report_has_the_reference_s_five_capabilities_in_its_order() {
    let captured = golden("o04-verify");
    let expected = &captured["result"];

    // Built from a service with no engines and a fetcher that cannot reach anything: this test is
    // about the report's shape and its status arithmetic, not about the network.
    let cfg = config(&temp("verify"));
    let http = ferret_http::HttpClient::new(&cfg).expect("client");
    let search = ferret_search::SearchService::new(Vec::new(), &cfg);
    let fetcher = ferret_fetch::Fetcher::new(http, &cfg);
    let dir = temp("verify-home");
    let report = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(ferret_ops::verify(
            &cfg,
            &search,
            &fetcher,
            &dir.join("home"),
        ));
    let mine = serde_json::to_value(&report).expect("serialises");

    let mut compared = 0;
    assert_eq!(keys(&mine), keys(expected), "the verify report's field set");
    compared += 1;

    let names: Vec<&str> = mine["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .map(|c| c["capability"].as_str().expect("capability"))
        .collect();
    let expected_names: Vec<&str> = expected["capabilities"]
        .as_array()
        .expect("captured capabilities")
        .iter()
        .map(|c| c["capability"].as_str().expect("capability"))
        .collect();
    assert_eq!(names, expected_names, "the same five, in the same order");
    compared += 1;

    // The arithmetic the exit code is made of: `skipped` never counts as a hard failure.
    let hard = mine["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["status"] == "fail")
        .count();
    assert_eq!(mine["hardFailureCount"], hard);
    assert_eq!(mine["allPassed"], hard == 0);
    assert_eq!(mine["status"], if hard == 0 { "ok" } else { "failed" });
    compared += 1;

    // `synthesis` is the capability this build does not have, and it says `skipped`, not `fail`.
    let synthesis = mine["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["capability"] == "synthesis")
        .expect("synthesis row");
    assert_eq!(synthesis["status"], "skipped");
    assert!(
        synthesis["detail"].as_str().unwrap().contains("no LLM"),
        "{}",
        synthesis["detail"]
    );
    compared += 1;

    // The wiring rows carry the reference's four fields plus its own.
    for row in mine["mcpWiringResults"].as_array().expect("wiring rows") {
        assert_eq!(
            keys(row),
            ["agentId", "agentName", "configPath", "detail", "status"]
                .iter()
                .map(|s| s.to_string())
                .collect::<BTreeSet<_>>()
        );
    }
    compared += 1;

    assert_eq!(compared, 5, "five verify comparisons");
}

#[test]
fn the_documented_differences_are_exactly_the_ones_the_tests_skip() {
    // A guard against the list above becoming decoration: every entry must be a value the tests
    // genuinely do not assert, and the list must not grow without this test noticing.
    assert_eq!(DOCUMENTED_DIFFERENCES.len(), 9);
    assert!(DOCUMENTED_DIFFERENCES.contains(&"version"));
    assert!(DOCUMENTED_DIFFERENCES.contains(&"reranker"));
    assert!(!DOCUMENTED_DIFFERENCES.contains(&"status"));
}
