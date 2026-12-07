//! The search parameter surface: refusals, tier behaviour, and the read plan.
//!
//! These run offline. A server with no engines is enough to prove the parts that must happen
//! *before* any dispatch, and the reading pass is tested at its own module boundary in
//! `ferret-fetch`.

use std::sync::Arc;

use ferret_config::Config;
use ferret_fetch::Fetcher;
use ferret_mcp::handlers::Failure;
use ferret_mcp::{SearchParams, WebferretServer};
use ferret_search::SearchService;

fn server() -> WebferretServer {
    let data_dir = std::env::temp_dir().join(format!(
        "ferret-mcp-search-params-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let cfg = Config {
        data_dir,
        cache_enabled: false,
        ..Config::default()
    };
    let search = SearchService::new(Vec::new(), &cfg);
    let fetcher = Fetcher::from_config(&cfg).expect("an HTTP client builds without the network");
    WebferretServer::new(Arc::new(search), Arc::new(fetcher))
}

fn params(query: &str) -> SearchParams {
    serde_json::from_value(serde_json::json!({ "query": query })).expect("minimal search params")
}

#[tokio::test]
async fn read_above_the_cap_is_refused_by_sentence() {
    let mut p = params("rust async");
    p.read = Some(4);
    match server().search_json(p).await {
        Err(Failure::InvalidParams { message, .. }) => {
            assert_eq!(message, "read must be a whole number from 0 to 3; got 4");
        }
        other => panic!("expected an invalid-params refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn time_range_cannot_be_combined_with_an_explicit_bound() {
    let mut p = params("rust async");
    p.time_range = Some(ferret_core::TimeRange::Week);
    p.from_date = Some("2026-01-01".into());
    assert!(matches!(
        server().search_json(p).await,
        Err(Failure::InvalidParams { .. })
    ));
}

#[tokio::test]
async fn a_malformed_date_is_refused_with_the_field_name() {
    let mut p = params("rust async");
    p.from_date = Some("2026-6-1".into());
    match server().search_json(p).await {
        Err(Failure::InvalidParams { message, .. }) => {
            assert!(message.contains("from_date"), "{message}");
        }
        other => panic!("expected an invalid-params refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn an_unknown_depth_is_a_deserialization_error_not_a_silent_fallback() {
    let parsed = serde_json::from_value::<SearchParams>(serde_json::json!({
        "query": "rust async",
        "search_depth": "turbo"
    }));
    assert!(parsed.is_err(), "an unknown tier must not be accepted");
}

#[tokio::test]
async fn a_fast_tier_never_reads_even_when_read_is_set() {
    let mut p = params("rust async");
    p.search_depth = Some(ferret_core::SearchDepth::Fast);
    p.read = Some(2);
    let reply = server().search_json(p).await.expect("a valid call");
    let value = reply.value;
    assert_eq!(value["fetch_time_ms"], 0);
    let warning = value["notice"].as_str().unwrap_or_default();
    assert!(
        warning.contains("does not read result pages"),
        "an explicit read the tier cannot honour must be labelled: {warning}"
    );
}

#[tokio::test]
async fn an_ultra_fast_miss_answers_with_a_notice_and_no_dispatch() {
    let mut p = params("rust async");
    p.search_depth = Some(ferret_core::SearchDepth::UltraFast);
    let reply = server().search_json(p).await.expect("a valid call");
    let value = reply.value;
    assert_eq!(value["status"], serde_json::json!("empty"));
    assert_eq!(value["results"], serde_json::json!([]));
    let warning = value["notice"].as_str().unwrap_or_default();
    assert!(warning.to_lowercase().contains("cache miss"), "{warning}");
    assert_eq!(
        value["engine_telemetry"],
        serde_json::json!([]),
        "a cache-only tier must not dispatch"
    );
}

#[tokio::test]
async fn an_empty_dispatch_is_an_empty_success() {
    let reply = server()
        .search_json(params("rust async"))
        .await
        .expect("a valid call");
    assert!(!reply.is_error);
    assert_eq!(reply.value["status"], serde_json::json!("empty"));
    assert_ne!(reply.value["status"], serde_json::json!("failed"));
}
