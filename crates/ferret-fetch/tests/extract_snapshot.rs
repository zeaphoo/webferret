//! `extract` against the captures.
//!
//! The contract for this tool was derived from 8 real runs of the reference, so the
//! comparison that matters is "does this port produce the same `data` for the same URL
//! and mode". It needs the network, so it is `#[ignore]`d and run deliberately:
//!
//!     cargo test -p ferret-fetch --test extract_snapshot -- --ignored
//!
//! A difference here is not automatically a defect: a page that changed since the
//! capture will differ, and the fixture's `captured_at` is in the snapshot. The test reports
//! which field differs so the reader can judge.

use std::path::PathBuf;

use ferret_config::Config;
use ferret_core::ExtractMode;
use ferret_fetch::extract_tool::{self, ExtractRequest};
use ferret_fetch::{FetchRequest, Fetcher};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn mode_of(name: &str) -> ExtractMode {
    match name {
        "metadata" => ExtractMode::Metadata,
        "tables" => ExtractMode::Tables,
        "selector" => ExtractMode::Selector,
        other => panic!("snapshot names a mode this test does not know: {other}"),
    }
}

#[tokio::test]
#[ignore = "network: re-reads every captured extract fixture"]
async fn the_captured_extractions_reproduce() {
    let root = repo_root();
    let fixtures: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("testdata/fixtures/extracts.json")).unwrap(),
    )
    .unwrap();

    let data_dir = std::env::temp_dir().join(format!(
        "ferret-extract-snapshot-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let config = Config {
        data_dir,
        ..Config::default()
    };
    let fetcher = Fetcher::from_config(&config).unwrap();

    let mut compared = 0;
    let mut mismatched = 0;
    for fixture in fixtures["extracts"].as_array().unwrap() {
        let id = fixture["id"].as_str().unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join(format!("testdata/snapshots/extract/{id}.json")))
                .unwrap(),
        )
        .unwrap();
        let Some(expected) = snapshot["result"].get("data") else {
            continue;
        };
        let mode = mode_of(fixture["mode"].as_str().unwrap());
        let request = ExtractRequest {
            url: fixture["url"].as_str().unwrap().to_string(),
            mode,
            css_selector: fixture["css_selector"].as_str().map(str::to_string),
            multiple: fixture
                .get("multiple")
                .and_then(|m| m.as_bool())
                .unwrap_or(false),
            named_schema: None,
        };

        let outcome = fetcher
            .fetch(
                &request.url,
                &FetchRequest {
                    render: false,
                    force_refresh: true,
                    headers: Vec::new(),

                    ..FetchRequest::default()
                },
            )
            .await;
        if outcome.failure.is_some() {
            eprintln!("{id}: skipped, the page could not be read");
            continue;
        }
        let html = outcome
            .raw_html
            .clone()
            .unwrap_or_else(|| outcome.payload.markdown.clone());
        let (extracted, notice) = extract_tool::run(&request, &html);
        let produced = extract_tool::output_for(&request, extracted, 0, &outcome.payload.url);
        compared += 1;

        if let Some(notice) = notice {
            eprintln!("{id}: {notice}");
            continue;
        }
        let ours = serde_json::to_value(&produced.data).unwrap();
        if &ours != expected {
            mismatched += 1;
            eprintln!("{id}: data differs\n  ours: {ours}\n  was : {expected}");
        }
    }

    // The count is asserted, not merely non-zero: a fixture that could not be fetched is skipped
    // with a message, and a test that quietly compared seven of eight reads exactly like a pass.
    assert_eq!(
        compared, 8,
        "{compared} of 8 fixtures were compared; a skipped fetch proves nothing about extraction"
    );
    assert_eq!(
        mismatched, 0,
        "{mismatched} of {compared} captured extractions no longer reproduce"
    );
}
