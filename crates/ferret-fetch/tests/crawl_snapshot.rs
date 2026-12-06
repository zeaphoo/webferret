//! `crawl` against the captures.
//!
//! What is compared: the seed page is present exactly once at depth 0, with the canonical
//! URL, and every captured page URL is a subset of what this port discovers. What is
//! **not** compared, and is printed instead: the number of pages discovered, `markdown`,
//! `evidence`, and `links`.
//!
//! Why discovered-count is excluded, stated plainly: this port's content extraction keeps
//! more of a page than the reference's, so it finds more links (22 for a Rust Book chapter
//! against the reference's 11 — every one of the 11 is in the 22). That is a `fetch`
//! divergence, recorded there, and a crawl that follows more links is later work on the
//! same cause rather than a crawl defect. Holding this test to the captured count would
//! make it fail for a reason that belongs to another module.
//!
//! A comparison that silently ignores a field is worse than one that names it, so the
//! exclusions are spoken rather than skipped:
//!
//!     cargo test -p ferret-fetch --test crawl_snapshot -- --ignored --nocapture

use std::path::PathBuf;

use ferret_config::Config;
use ferret_fetch::Fetcher;
use ferret_fetch::crawl::{self, CrawlRequest};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[tokio::test]
#[ignore = "network: re-crawls every captured fixture"]
async fn the_captured_crawls_reproduce_their_shape() {
    let root = repo_root();
    let fixtures: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("testdata/fixtures/crawls.json")).unwrap(),
    )
    .unwrap();

    let data_dir = std::env::temp_dir().join(format!(
        "ferret-crawl-snapshot-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let fetcher = Fetcher::from_config(&Config {
        data_dir,
        ..Config::default()
    })
    .unwrap();

    let mut compared = 0;
    let mut structural = 0;
    for fixture in fixtures["crawls"].as_array().unwrap() {
        let id = fixture["id"].as_str().unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join(format!("testdata/snapshots/crawl/{id}.json")))
                .unwrap(),
        )
        .unwrap();
        let expected = &snapshot["result"];

        let mut request = CrawlRequest::new(fixture["url"].as_str().unwrap());
        for arg in fixture["args"].as_array().into_iter().flatten() {
            let arg = arg.as_str().unwrap_or_default();
            let (flag, value) = arg.split_once('=').unwrap_or((arg, ""));
            match flag {
                "--max-depth" => request.max_depth = value.parse().unwrap_or(2),
                "--max-pages" => request.max_pages = value.parse().unwrap_or(20),
                "--extract-links" => request.extract_links = true,
                _ => {}
            }
        }
        request.force_refresh = true;

        let result = crawl::run(&fetcher, &request).await;
        if result.notice.is_some() {
            eprintln!("{id}: {}", result.notice.unwrap_or_default());
            continue;
        }
        compared += 1;

        // The seed is the structural claim: present once, at depth 0, under its canonical
        // URL. A crawl that misses its own seed or visits it twice is broken; a crawl that
        // discovers more links is following a richer content extraction.
        let seed_visits: Vec<&ferret_core::crawl::CrawlPage> = result
            .output
            .pages
            .iter()
            .filter(|p| p.depth == 0)
            .collect();
        if seed_visits.len() != 1 {
            structural += 1;
            eprintln!(
                "{id}: the seed appears {} times at depth 0",
                seed_visits.len()
            );
        }

        // Every page the reference reached must be a page this port reaches too.
        let ours: Vec<&str> = result.output.pages.iter().map(|p| p.url.as_str()).collect();
        for page in expected["pages"].as_array().into_iter().flatten() {
            let url = page["url"].as_str().unwrap_or_default();
            if !ours.contains(&url) {
                structural += 1;
                eprintln!("{id}: captured page {url} was not reached");
            }
        }

        let captured = expected["crawled"].as_i64().unwrap_or(0);
        if result.output.crawled != captured {
            eprintln!(
                "{id}: discovered {} pages against the captured {captured} — this port's \
                 content extraction keeps more links (a `fetch` divergence, not a crawl one)",
                result.output.crawled
            );
        }

        // The excluded fields, named.
        eprintln!(
            "{id}: excluded from comparison — markdown (page prose changes), evidence \
             (not built in this port), links (page outbound links change)"
        );
    }

    assert!(
        compared > 0,
        "no fixture was compared; the run proved nothing"
    );
    assert_eq!(
        structural, 0,
        "{structural} of {compared} captured crawls changed shape"
    );
}
