//! Contract tests against the real capture.
//!
//! These are the second half of "shape parity": they prove the Rust types accept
//! every byte the reference actually emitted. They run offline and need no
//! fixture tooling, so they are the cheapest possible regression gate.
//!
//! The stronger, directional check (Rust output reproduces golden output) lives
//! in `ferret-parity`; these tests catch the opposite failure — a type that
//! cannot even read the reference's own output.

use std::fs;
use std::path::PathBuf;

use ferret_core::{FetchOutput, SearchOutput};
use serde_json::Value;

fn golden_dir(tool: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../parity/golden")
        .join(tool)
}

fn golden_files(tool: &str) -> Vec<(String, Value)> {
    let dir = golden_dir(tool);
    let mut out = Vec::new();
    let mut entries: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    entries.sort();
    for path in entries {
        let raw = fs::read_to_string(&path).expect("read golden");
        let rec: Value = serde_json::from_str(&raw).expect("parse golden record");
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
    assert!(!out.is_empty(), "no golden results under {}", dir.display());
    out
}

#[test]
fn every_captured_search_response_deserializes() {
    let files = golden_files("search");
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
    let files = golden_files("fetch");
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
    let files = golden_files("search");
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
    let files = golden_files("search");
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
    let files = golden_files("search");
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
    let files = golden_files("search");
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

// ---------------------------------------------------------------------------
// Closed value sets (tasks.md 2.3)
// ---------------------------------------------------------------------------

mod enums {
    use ferret_core::*;

    /// Deserialize `"value"` into `$ty` and serialize it back.
    macro_rules! round_trip {
        ($ty:ty, $value:expr) => {{
            let wire = serde_json::to_string(&$value).expect("serialize variant");
            let back: $ty = serde_json::from_str(&wire).expect("deserialize variant");
            assert_eq!(back, $value, "round-trip changed the value");
            wire.trim_matches('"').to_string()
        }};
    }

    /// Map a contract path to the enum that owns it.
    ///
    /// Returns `None` for a path the Rust side does not model, which the test
    /// treats as a failure: a new row in `contracts/enums.md` means a new enum is
    /// owed.
    fn check(path: &str, wire_value: &str) -> Result<(), String> {
        fn parse<T>(wire: &str) -> Result<T, String>
        where
            T: serde::de::DeserializeOwned + serde::Serialize + PartialEq + std::fmt::Debug,
        {
            let quoted = format!("{wire:?}");
            let v: T = serde_json::from_str(&quoted).map_err(|e| format!("{e}"))?;
            let back = serde_json::to_string(&v).map_err(|e| format!("{e}"))?;
            if back != quoted {
                return Err(format!("round-trip changed {quoted} into {back}"));
            }
            Ok(v)
        }

        match path {
            "status" => parse::<SearchStatus>(wire_value).map(|v| {
                let _ = round_trip!(SearchStatus, v);
            }),
            "reason" => parse::<SearchStatusReason>(wire_value).map(|v| {
                let _ = round_trip!(SearchStatusReason, v);
            }),
            "query_understanding.intent" => parse::<Vertical>(wire_value).map(|v| {
                let _ = round_trip!(Vertical, v);
            }),
            "engine_telemetry[].outcome" => parse::<EngineOutcome>(wire_value).map(|v| {
                let _ = round_trip!(EngineOutcome, v);
            }),
            "engine_warnings[].code" => parse::<EngineWarningCode>(wire_value).map(|v| {
                let _ = round_trip!(EngineWarningCode, v);
            }),
            "results[].fetch_failed" => parse::<FetchFailedReason>(wire_value).map(|v| {
                let _ = round_trip!(FetchFailedReason, v);
            }),
            "fetch_method" => parse::<FetchMethod>(wire_value).map(|v| {
                let _ = round_trip!(FetchMethod, v);
            }),
            "content_completeness.level" => parse::<ContentLevel>(wire_value).map(|v| {
                let _ = round_trip!(ContentLevel, v);
            }),
            "content_completeness.reason" => parse::<ContentReason>(wire_value).map(|v| {
                let _ = round_trip!(ContentReason, v);
            }),
            "content_completeness.settled_by" => parse::<SettledBy>(wire_value).map(|v| {
                let _ = round_trip!(SettledBy, v);
            }),
            "hunks[].change_type" => parse::<DiffChangeType>(wire_value).map(|v| {
                let _ = round_trip!(DiffChangeType, v);
            }),
            "steps[].action" => parse::<AgentStepAction>(wire_value).map(|v| {
                let _ = round_trip!(AgentStepAction, v);
            }),
            "depth" => parse::<ResearchDepth>(wire_value).map(|v| {
                let _ = round_trip!(ResearchDepth, v);
            }),
            "brief.query_type" => parse::<ResearchQueryType>(wire_value).map(|v| {
                let _ = round_trip!(ResearchQueryType, v);
            }),
            "brief.sections.overview.cross_references[].confidence" => {
                parse::<ResearchConfidence>(wire_value).map(|v| {
                    let _ = round_trip!(ResearchConfidence, v);
                })
            }
            "rejected_sources[].reason" => parse::<SourceRejectReason>(wire_value).map(|v| {
                let _ = round_trip!(SourceRejectReason, v);
            }),
            "rejected_sources[].stage" => parse::<SourceRejectStage>(wire_value).map(|v| {
                let _ = round_trip!(SourceRejectStage, v);
            }),
            "jobs[].status" => parse::<WatchJobStatus>(wire_value).map(|v| {
                let _ = round_trip!(WatchJobStatus, v);
            }),
            "mode" => parse::<ExtractMode>(wire_value).map(|v| {
                let _ = round_trip!(ExtractMode, v);
            }),
            other => Err(format!("no Rust enum is mapped to contract path `{other}`")),
        }
    }

    /// Every closed value set the capture identified must deserialize, and must
    /// serialize back byte-identically. A silent rename here is invisible in code
    /// review and fatal on the wire.
    #[test]
    fn every_contract_enum_value_round_trips() {
        let md = include_str!("../../../contracts/enums.md");
        let mut checked = 0;
        let mut failures = Vec::new();

        for line in md.lines() {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            if cells.len() < 5 || cells[2].is_empty() || !cells[2].starts_with('`') {
                continue;
            }
            let path = cells[2].trim_matches('`');
            for raw in cells[3].split(',') {
                let value = raw.trim().trim_matches('`');
                if value.is_empty() || value == "observed values" {
                    continue;
                }
                checked += 1;
                if let Err(e) = check(path, value) {
                    failures.push(format!("{path} = {value}: {e}"));
                }
            }
        }

        assert!(
            checked > 0,
            "no enum values parsed out of contracts/enums.md"
        );
        assert!(
            failures.is_empty(),
            "{} of {checked} contract enum values failed:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// A value outside the closed set must be rejected, not coerced.
    #[test]
    fn an_invented_status_is_rejected() {
        let err = serde_json::from_str::<SearchStatus>("\"not_a_real_status\"");
        assert!(
            err.is_err(),
            "SearchStatus must not accept an invented value"
        );
    }

    #[test]
    fn enums_serialize_as_snake_case() {
        assert_eq!(
            serde_json::to_string(&SearchStatus::Partial).unwrap(),
            "\"partial\""
        );
        assert_eq!(
            serde_json::to_string(&EngineWarningCode::Http429).unwrap(),
            "\"http_429\""
        );
        assert_eq!(
            serde_json::to_string(&FetchMethod::TlsImpersonation).unwrap(),
            "\"tls_impersonation\""
        );
        assert_eq!(
            serde_json::to_string(&FetchFailedReason::StageTimeout).unwrap(),
            "\"stage_timeout\""
        );
    }
}
