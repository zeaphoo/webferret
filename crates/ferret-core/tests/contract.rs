//! Contract tests against the captured snapshots.
//!
//! These prove the Rust types accept every byte the captures contain. They run
//! offline and need no fixture tooling, so they are the cheapest possible
//! regression gate.
//!
//! `snapshots.rs` adds the stronger directional check: every captured payload is
//! deserialized, re-serialized, and compared value-for-value and key-for-key.

use std::fs;
use std::path::PathBuf;

use ferret_core::{FetchOutput, SearchOutput};
use serde_json::Value;

fn snapshot_dir(tool: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/snapshots")
        .join(tool)
}

fn snapshot_files(tool: &str) -> Vec<(String, Value)> {
    let dir = snapshot_dir(tool);
    let mut out = Vec::new();
    let mut entries: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    entries.sort();
    for path in entries {
        let raw = fs::read_to_string(&path).expect("read snapshot");
        let rec: Value = serde_json::from_str(&raw).expect("parse snapshot record");
        let id = rec["meta"]["id"]
            .as_str()
            .unwrap_or("<unknown>")
            .to_string();
        let result = rec["result"].clone();
        if result.is_null() {
            continue;
        }
        out.push((id, result));
    }
    assert!(
        !out.is_empty(),
        "no snapshot results under {}",
        dir.display()
    );
    out
}

#[test]
fn every_captured_search_response_deserializes() {
    let files = snapshot_files("search");
    let mut failures = Vec::new();
    for (id, result) in &files {
        if let Err(e) = serde_json::from_value::<SearchOutput>(result.clone()) {
            failures.push(format!("{id}: {e}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} search captures failed to deserialize:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );
}

#[test]
fn every_captured_fetch_response_deserializes() {
    let files = snapshot_files("fetch");
    let mut failures = Vec::new();
    for (id, result) in &files {
        if let Err(e) = serde_json::from_value::<FetchOutput>(result.clone()) {
            failures.push(format!("{id}: {e}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} fetch captures failed to deserialize:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );
}

/// `tasks.md` 2.2: the capture shows integer-valued floats (`final: 1`). A `f64`
/// must accept `1`; an `i64` would reject `0.83`.
#[test]
fn integer_valued_scores_deserialize_as_floats() {
    let files = snapshot_files("search");
    let (_, result) = files
        .iter()
        .find(|(_, r)| {
            r["results"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x["evidence_score"]["final"].is_i64()))
        })
        .expect("capture should contain at least one integer-valued evidence score");

    let out: SearchOutput = serde_json::from_value(result.clone()).expect("deserialize");
    let first = &out.results[0];
    assert!(
        first.evidence_score.r#final.is_finite(),
        "integer-valued score became a non-finite float"
    );
}

/// A conditional field must round-trip as **absent**, not `null`. If this ever
/// fails, the wire format changed and every caller's `?.` became a `null` check.
#[test]
fn absent_conditional_fields_stay_absent() {
    let files = snapshot_files("search");
    let (id, result) = files
        .iter()
        .find(|(_, r)| r.get("warning").is_none())
        .expect("capture should contain a search response without `warning`");

    let parsed: SearchOutput = serde_json::from_value(result.clone()).expect("deserialize");
    assert!(parsed.warning.is_none(), "{id}: warning should be None");

    let again = serde_json::to_value(&parsed).expect("serialize");
    assert!(
        again.get("warning").is_none(),
        "{id}: `warning` must be absent after round-trip, got {:?}",
        again.get("warning")
    );
}

/// A nullable-but-required field must round-trip as `null` **present**, not
/// absent. `query_understanding.date_hint` is the case the capture pins.
#[test]
fn nullable_required_fields_serialize_as_null() {
    let files = snapshot_files("search");
    let (id, result) = files
        .iter()
        .find(|(_, r)| {
            r["query_understanding"]
                .get("date_hint")
                .is_some_and(Value::is_null)
        })
        .expect("capture should contain a null date_hint");

    let parsed: SearchOutput = serde_json::from_value(result.clone()).expect("deserialize");
    let again = serde_json::to_value(&parsed).expect("serialize");
    assert!(
        again["query_understanding"]
            .get("date_hint")
            .is_some_and(Value::is_null),
        "{id}: date_hint must stay present and null"
    );
}

/// A missing required key must be an error, not a silent `None`. Without this,
/// a field whose name changed upstream would look like "the reference stopped
/// sending it" instead of a contract break.
#[test]
fn missing_required_key_is_an_error() {
    let files = snapshot_files("search");
    let (_, mut result) = files[0].clone();
    result
        .as_object_mut()
        .expect("object")
        .remove("engine_telemetry");
    let err = serde_json::from_value::<SearchOutput>(result)
        .expect_err("a missing required field must not deserialize");
    assert!(
        err.to_string().contains("engine_telemetry"),
        "error should name the missing field, got: {err}"
    );
}

#[test]
fn an_invented_status_is_rejected() {
    let err = serde_json::from_str::<ferret_core::SearchStatus>("\"not_a_real_status\"");
    assert!(
        err.is_err(),
        "SearchStatus must not accept an invented value"
    );
}

#[test]
fn enums_serialize_as_snake_case() {
    assert_eq!(
        serde_json::to_string(&ferret_core::SearchStatus::Partial).unwrap(),
        "\"partial\""
    );
    assert_eq!(
        serde_json::to_string(&ferret_core::EngineWarningCode::Http429).unwrap(),
        "\"http_429\""
    );
    assert_eq!(
        serde_json::to_string(&ferret_core::FetchMethod::TlsImpersonation).unwrap(),
        "\"tls_impersonation\""
    );
    assert_eq!(
        serde_json::to_string(&ferret_core::FetchFailedReason::StageTimeout).unwrap(),
        "\"stage_timeout\""
    );
}
