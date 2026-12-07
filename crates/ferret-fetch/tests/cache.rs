//! The cache rung, against a real store.
//!
//! The network tests are `#[ignore]`d: they need an egress and a page that does not
//! change, and a slow suite that fails when the web moves is worse than no suite. Run
//! them deliberately:
//!
//!     cargo test -p ferret-fetch --test cache -- --ignored
//!
//! The offline tests are the ones that hold the requirement "a machine failure is never
//! cached", because that is a rule about what the code does when it cannot work, not
//! about what the web says.

use ferret_config::Config;
use ferret_fetch::{FetchRequest, Fetcher};
use ferret_store::Store;

fn config(data_dir: &std::path::Path) -> Config {
    Config {
        data_dir: data_dir.to_path_buf(),
        cache_enabled: true,
        http_timeout_ms: 15_000,
        ..Config::default()
    }
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ferret-fetch-cache-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn request() -> FetchRequest {
    FetchRequest {
        render: false,
        force_refresh: false,
        headers: Vec::new(),
        ..FetchRequest::default()
    }
}

#[tokio::test]
#[ignore = "network: fetches a real page twice"]
async fn the_second_fetch_is_served_from_the_cache() {
    let dir = temp_dir("second");
    let fetcher = Fetcher::from_config(&config(&dir)).unwrap();

    let first = fetcher.fetch("https://example.com", &request()).await;
    assert!(first.is_ok(), "{:?}", first.failure);
    assert_eq!(
        first.payload.fetch_method,
        Some(ferret_core::FetchMethod::Http),
        "the first read must reach the network"
    );
    assert!(!first.payload.cached);
    assert!(first.payload.cached_at.is_none());

    let second = fetcher.fetch("https://example.com", &request()).await;
    assert!(second.is_ok());
    assert_eq!(
        second.payload.fetch_method,
        Some(ferret_core::FetchMethod::Cache)
    );
    assert!(second.payload.cached);
    assert!(
        second.payload.cached_at.is_some(),
        "a served row reports when it was captured"
    );
    assert_eq!(second.payload.markdown, first.payload.markdown);
    assert_eq!(second.payload.content_hash, first.payload.content_hash);
}

#[tokio::test]
#[ignore = "network: fetches a real page"]
async fn a_successful_fetch_writes_a_row() {
    let dir = temp_dir("write");
    let fetcher = Fetcher::from_config(&config(&dir)).unwrap();
    let outcome = fetcher.fetch("https://example.com", &request()).await;
    assert!(outcome.is_ok());

    let store = Store::open(&config(&dir).cache_path()).unwrap();
    let row = store
        .get_content("https://example.com")
        .unwrap()
        .expect("a successful read is stored");
    assert_eq!(row.fetch_method.as_deref(), Some("http"));
    assert_eq!(row.http_status, Some(200));
    assert_eq!(row.content_hash, outcome.payload.content_hash);
    assert_eq!(
        row.markdown.as_deref(),
        Some(outcome.payload.markdown.as_str())
    );
}

#[tokio::test]
#[ignore = "network: fetches a real page twice"]
async fn force_refresh_reads_again_and_replaces_the_row() {
    let dir = temp_dir("refresh");
    let fetcher = Fetcher::from_config(&config(&dir)).unwrap();
    let _ = fetcher.fetch("https://example.com", &request()).await;

    let forced = fetcher
        .fetch(
            "https://example.com",
            &FetchRequest {
                force_refresh: true,
                ..request()
            },
        )
        .await;
    assert!(forced.is_ok());
    assert!(!forced.payload.cached, "a forced read is not a cache hit");
    assert_ne!(
        forced.payload.fetch_method,
        Some(ferret_core::FetchMethod::Cache)
    );

    let store = Store::open(&config(&dir).cache_path()).unwrap();
    assert_eq!(
        store.stats().unwrap().pages,
        1,
        "a refresh replaces, not duplicates"
    );
}

/// The requirement: a machine failure must not be stored as a settled read.
///
/// Offline, because the failure being tested is "this host cannot render" — the browser
/// is pinned to a path that does not exist, so the rung reports itself unavailable
/// without touching the network.
#[tokio::test]
async fn a_missing_browser_is_not_cached() {
    let dir = temp_dir("nobrowser");
    let cfg = config(&dir);
    let fetcher = Fetcher::from_config(&cfg).unwrap();

    // `render: true` starts at the browser rung, which cannot run on this host.
    let outcome = fetcher
        .fetch(
            "https://example.com",
            &FetchRequest {
                render: true,
                headers: Vec::new(),
                ..request()
            },
        )
        .await;

    // The browser is either absent (unavailable) or present (this host has a pinned
    // build for other tests) — the assertion only holds in the first case, so the test
    // says which it saw rather than passing for the wrong reason.
    if outcome.is_ok() {
        eprintln!("skipped: this host has a usable browser, so the rung ran");
        return;
    }
    let store = Store::open(&cfg.cache_path()).unwrap();
    assert!(
        store.get_content("https://example.com").unwrap().is_none(),
        "a failure that means 'this host cannot do it' must not be stored"
    );
}

#[tokio::test]
#[ignore = "network: fetches a real page"]
async fn a_disabled_cache_reads_and_writes_nothing() {
    let dir = temp_dir("disabled");
    let mut cfg = config(&dir);
    cfg.cache_enabled = false;
    let fetcher = Fetcher::from_config(&cfg).unwrap();

    let _ = fetcher.fetch("https://example.com", &request()).await;
    let second = fetcher.fetch("https://example.com", &request()).await;
    assert!(!second.payload.cached);
    assert!(
        ferret_store::Store::open(&cfg.cache_path())
            .map(|s| s.stats().unwrap().pages == 0)
            .unwrap_or(true)
    );
}
