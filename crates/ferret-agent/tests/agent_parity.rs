//! What this port's `agent` says, next to what the reference said in the same situations.
//!
//! Seven captures, and most of them cannot be compared by value: the two implementations do not see
//! the same web, so a captured source list is a record of what one host's engines answered on one
//! afternoon. What *can* be compared is everything the agent decides before and after the network:
//!
//! * the refusal sentences (two captures — the limits are the reference's),
//! * the plan step's wording and counts (three captures — keyword extraction is deterministic),
//! * the partial-failure warning and the sentence that stands in for an answer when every fetch
//!   failed (one capture).
//!
//! Everything compared here is offline: no request is made, so these assertions cannot flake into
//! agreement and cannot pass by skipping. The count of comparisons is asserted for the same reason
//! the other parity suites assert theirs — a test that silently compares nothing reads exactly like
//! a test that passes.

use std::path::{Path, PathBuf};

use ferret_agent::pipeline::{plan_step, synthesize};
use ferret_agent::plan::plan_execution;

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../parity/golden/agent")
        .canonicalize()
        .expect("parity/golden/agent exists")
}

fn captured(id: &str) -> serde_json::Value {
    let path = golden_dir().join(format!("{id}.json"));
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let record: serde_json::Value = serde_json::from_str(&raw).expect("valid capture");
    record["result"].clone()
}

fn config() -> ferret_config::Config {
    ferret_config::Config::load_with(&Default::default(), None).expect("config")
}

#[test]
fn the_captured_refusals_are_this_ports_refusals() {
    let mut compared = 0;

    // a04: max_pages above the cap.
    let a04 = captured("a04-bad-max-pages");
    let request = ferret_agent::AgentRequest {
        prompt: "what is rust".to_string(),
        max_pages: Some(500),
        ..Default::default()
    };
    let refusal = ferret_agent::validate(&request, &config()).expect_err("500 pages is refused");
    assert_eq!(
        refusal.reason,
        a04["error"].as_str().expect("captured error"),
        "the cap's sentence is the contract"
    );
    compared += 1;

    // a05: max_time_ms above the cap.
    let a05 = captured("a05-bad-max-time");
    let request = ferret_agent::AgentRequest {
        prompt: "what is rust".to_string(),
        max_time_ms: Some(700_000),
        ..Default::default()
    };
    let refusal = ferret_agent::validate(&request, &config()).expect_err("700s is refused");
    assert_eq!(
        refusal.reason,
        a05["error"].as_str().expect("captured error")
    );
    compared += 1;

    assert_eq!(compared, 2, "two refusal sentences are compared");
}

#[test]
fn the_captured_plan_steps_are_this_ports_plan_steps() {
    // Each fixture's prompt, its seed URLs, and the step detail the reference reported.
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "a01-keyword-plan",
            "what is a visibility map in postgres",
            &[],
        ),
        (
            "a02-explicit-urls",
            "summarise this page",
            &["https://en.wikipedia.org/wiki/Bloom_filter"],
        ),
        (
            "a03-url-in-prompt",
            "summarise https://en.wikipedia.org/wiki/SQLite and note the journal modes",
            &[],
        ),
        (
            "a07-partial-fail",
            "summarise the notes",
            &["http://127.0.0.1:9/nothing"],
        ),
    ];

    let mut compared = 0;
    for (id, prompt, seeds) in cases {
        let captured = captured(id);
        let expected = captured["steps"]
            .as_array()
            .and_then(|steps| steps.iter().find(|s| s["action"] == "plan"))
            .and_then(|s| s["detail"].as_str())
            .unwrap_or_else(|| panic!("{id} has a plan step"));
        let seeds: Vec<String> = seeds.iter().map(|s| s.to_string()).collect();
        let plan = plan_execution(prompt, &seeds);
        assert_eq!(
            plan_step(&plan).detail,
            expected,
            "{id}: the plan step's wording and counts"
        );
        compared += 1;
    }

    assert_eq!(compared, 4, "four plan steps are compared");
}

#[test]
fn the_partial_failure_warning_and_the_stand_in_sentence_match_the_capture() {
    let a07 = captured("a07-partial-fail");
    assert_eq!(a07["pages_fetched"], 0);
    assert_eq!(a07["sources"].as_array().map(Vec::len), Some(1));

    let warning = a07["warning"].as_str().expect("captured warning");
    assert_eq!(
        warning, "fetch failed for all 1 candidate page(s); no content available for synthesis",
        "the warning is the sentence the caller acts on"
    );

    // The stand-in sentence, rebuilt from a source with the reference's own failure message. The
    // message text is the one thing here that comes from the fetch layer rather than from the
    // agent, so it is passed in rather than asserted on.
    let result = synthesize(
        "summarise the notes",
        &[ferret_agent::AgentSource {
            url: "http://127.0.0.1:9/nothing".to_string(),
            title: String::new(),
            markdown_content: String::new(),
            fetched: false,
            fetch_error: Some("fetch failed".to_string()),
        }],
    );
    assert_eq!(result, a07["result"].as_str().expect("captured result"));
}

#[test]
fn every_capture_says_no_model_was_involved() {
    let mut compared = 0;
    for entry in std::fs::read_dir(golden_dir()).expect("golden dir") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|e| e == "json") {
            let record = captured(path.file_stem().unwrap().to_str().unwrap());
            assert_eq!(
                record["sampling_supported"],
                serde_json::Value::Bool(false),
                "{}: the reference had no sampling client either",
                path.display()
            );
            compared += 1;
        }
    }
    assert_eq!(compared, 7, "all seven agent captures are checked");
}
