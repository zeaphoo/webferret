//! Snapshot regression: every captured payload must survive a round trip through
//! the Rust types without losing, renaming, or inventing a field.
//!
//! The snapshots under `testdata/snapshots/` are the recorded wire output for
//! the eight tools. They are normal test data: this test needs no network, no
//! browser, and no model. It fails when a type stops accepting a shape that
//! clients already receive, or starts emitting a key the capture does not have.
//!
//! It is deliberately a test rather than a separate binary: `cargo test
//! --workspace` is the regression gate, and a failure has to be as easy to run
//! as any other unit test.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use ferret_core::types::cache::CacheOutput;
use ferret_core::types::crawl::CrawlOutput;
use ferret_core::types::diff::DiffOutput;
use ferret_core::types::extract::ExtractOutput;
use ferret_core::types::find_similar::FindSimilarOutput;
use ferret_core::types::watch::WatchOutput;
use ferret_core::{FetchOutput, SearchOutput};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

const TOOLS: &[&str] = &[
    "search",
    "fetch",
    "extract",
    "crawl",
    "diff",
    "find-similar",
    "cache",
    "watch",
];

fn snapshots_dir(tool: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/snapshots")
        .join(tool)
}

fn round_trip<T>(value: &Value) -> Result<Value, String>
where
    T: DeserializeOwned + Serialize,
{
    let typed: T = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    serde_json::to_value(&typed).map_err(|e| e.to_string())
}

fn round_trip_tool(tool: &str, value: &Value) -> Result<Value, String> {
    match tool {
        "search" => round_trip::<SearchOutput>(value),
        "fetch" => round_trip::<FetchOutput>(value),
        "extract" => round_trip::<ExtractOutput>(value),
        "crawl" => round_trip::<CrawlOutput>(value),
        "diff" => round_trip::<DiffOutput>(value),
        "find-similar" => round_trip::<FindSimilarOutput>(value),
        "cache" => round_trip::<CacheOutput>(value),
        "watch" => round_trip::<WatchOutput>(value),
        other => Err(format!("unknown tool {other}")),
    }
}

#[test]
fn every_captured_payload_round_trips_through_its_type() {
    let mut checked = 0;
    let mut failures = Vec::new();

    for tool in TOOLS {
        let dir = snapshots_dir(tool);
        let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        entries.sort();
        assert!(
            !entries.is_empty(),
            "no snapshots under {} — the regression corpus is missing",
            dir.display()
        );

        for path in entries {
            let raw = fs::read_to_string(&path).expect("read snapshot");
            let rec: Value = serde_json::from_str(&raw).expect("parse snapshot record");
            let Some(snapshot) = rec.get("result").filter(|v| !v.is_null()) else {
                continue;
            };
            let id = rec["meta"]["id"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| {
                    path.file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
            checked += 1;

            match round_trip_tool(tool, snapshot) {
                Err(e) => failures.push(format!("{tool}/{id}: deserialize: {e}")),
                Ok(round_tripped) => {
                    for diff in describe_value_diffs(snapshot, &round_tripped) {
                        failures.push(format!("{tool}/{id}: value: {diff}"));
                    }

                    let mut snapshot_keys = BTreeSet::new();
                    key_paths(snapshot, "", &mut snapshot_keys);
                    let mut rust_keys = BTreeSet::new();
                    key_paths(&round_tripped, "", &mut rust_keys);

                    for missing in snapshot_keys.difference(&rust_keys) {
                        failures.push(format!(
                            "{tool}/{id}: key-lost: `{missing}` exists in the snapshot but the Rust type dropped it"
                        ));
                    }
                    for extra in rust_keys.difference(&snapshot_keys) {
                        failures.push(format!(
                            "{tool}/{id}: key-invented: `{extra}` was emitted but is absent from the snapshot"
                        ));
                    }
                }
            }
        }
    }

    assert!(checked >= 100, "only {checked} snapshots were checked");
    assert!(
        failures.is_empty(),
        "{} snapshot regression failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Deep equality where two JSON numbers compare numerically.
///
/// `serde_json::Value` distinguishes `1` from `1.0`; a field that arrives as an
/// integer and leaves as a float is the same number on the wire.
fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => x == y,
            _ => x == y,
        },
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| json_eq(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, xv)| y.get(k).is_some_and(|yv| json_eq(xv, yv)))
        }
        _ => a == b,
    }
}

/// Human-readable value differences, capped so one bad snapshot cannot flood
/// the report.
fn describe_value_diffs(snapshot: &Value, rust: &Value) -> Vec<String> {
    fn walk(a: &Value, b: &Value, prefix: &str, out: &mut Vec<String>) {
        if out.len() >= 12 {
            return;
        }
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                for (k, xv) in x {
                    let path = if prefix.is_empty() {
                        k.clone()
                    } else {
                        format!("{prefix}.{k}")
                    };
                    match y.get(k) {
                        Some(yv) => walk(xv, yv, &path, out),
                        None => out.push(format!("`{path}` missing from Rust output")),
                    }
                }
            }
            (Value::Array(x), Value::Array(y)) => {
                if x.len() != y.len() {
                    out.push(format!("`{prefix}` length {} -> {}", x.len(), y.len()));
                }
                for (i, (xv, yv)) in x.iter().zip(y).enumerate() {
                    walk(xv, yv, &format!("{prefix}[{i}]"), out);
                }
            }
            _ if !json_eq(a, b) => {
                out.push(format!("`{prefix}` {} -> {}", summarize(a), summarize(b)));
            }
            _ => {}
        }
    }

    fn summarize(v: &Value) -> String {
        let s = v.to_string();
        if s.chars().count() > 60 {
            format!("{}…", s.chars().take(59).collect::<String>())
        } else {
            s
        }
    }

    let mut out = Vec::new();
    walk(snapshot, rust, "", &mut out);
    out
}

/// Every key path in a value, with array indices collapsed to `[]`.
fn key_paths(value: &Value, prefix: &str, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                out.insert(path.clone());
                key_paths(v, &path, out);
            }
        }
        Value::Array(items) => {
            let path = format!("{prefix}[]");
            for item in items {
                key_paths(item, &path, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_compare_numerically() {
        assert!(json_eq(&json!(1), &json!(1.0)));
        assert!(json_eq(&json!({"a": 2}), &json!({"a": 2.0})));
        assert!(!json_eq(&json!(1), &json!(2)));
    }

    #[test]
    fn key_sets_must_match_exactly() {
        assert!(!json_eq(&json!({"a": 1}), &json!({"a": 1, "b": 2})));
        assert!(!json_eq(&json!({"a": 1}), &json!({"b": 1})));
    }

    #[test]
    fn array_length_matters() {
        assert!(!json_eq(&json!([1, 2]), &json!([1, 2, 3])));
        assert!(json_eq(&json!([1, 2.0]), &json!([1.0, 2])));
    }

    #[test]
    fn key_paths_collapse_array_elements() {
        let mut out = BTreeSet::new();
        key_paths(
            &json!({"results": [{"url": "a"}, {"url": "b", "score": 1}]}),
            "",
            &mut out,
        );
        let expected: BTreeSet<String> = ["results", "results[].url", "results[].score"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn value_diffs_name_the_path() {
        let diffs = describe_value_diffs(&json!({"a": {"b": 1}}), &json!({"a": {"b": 2}}));
        assert_eq!(diffs.len(), 1);
        assert!(diffs[0].contains("a.b"), "{diffs:?}");
    }
}
