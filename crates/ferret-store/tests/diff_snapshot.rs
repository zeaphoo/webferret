//! Every captured diff, compared in full.
//!
//! This is the only snapshot test in the project that needs no network at all: a diff is a
//! pure function of two strings, and the fixtures carry those strings. So the comparison is
//! the whole payload, not a selection of fields — a difference here is a defect in the
//! engine and cannot be blamed on a page.
//!
//!     cargo test -p ferret-store --test diff_snapshot

use std::path::PathBuf;

use ferret_store::diff::{self, Granularity, Shape};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_captured_diffs_reproduce_exactly() {
    let root = repo_root();
    let fixtures: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("testdata/fixtures/diffs.json")).unwrap(),
    )
    .unwrap();

    let mut compared = 0;
    let mut mismatched = 0;
    for fixture in fixtures["diffs"].as_array().unwrap() {
        let id = fixture["id"].as_str().unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join(format!("testdata/snapshots/diff/{id}.json")))
                .unwrap(),
        )
        .unwrap();
        let Some(expected) = snapshot.get("result").filter(|v| !v.is_null()) else {
            continue;
        };

        let mut shape = Shape::Unified;
        let mut granularity = Granularity::Line;
        for arg in fixture["args"].as_array().into_iter().flatten() {
            let arg = arg.as_str().unwrap_or_default();
            if let Some(value) = arg.strip_prefix("--output=") {
                shape = Shape::parse(value).expect("known shape");
            }
            if let Some(value) = arg.strip_prefix("--granularity=") {
                granularity = Granularity::parse(value).expect("known granularity");
            }
        }

        let computed = diff::compute_diff(
            shape,
            granularity,
            fixture["old"].as_str().unwrap_or_default(),
            fixture["new"].as_str().unwrap_or_default(),
        );
        let ours = serde_json::to_value(diff::to_output(&computed)).unwrap();
        compared += 1;

        if &ours != expected {
            mismatched += 1;
            eprintln!("{id}: differs\n  ours: {ours}\n  was : {expected}");
        }
    }

    assert_eq!(
        compared, 6,
        "every fixture must be compared; a silent skip reads exactly like a pass"
    );
    assert_eq!(
        mismatched, 0,
        "{mismatched} of {compared} captured diffs differ"
    );
}
