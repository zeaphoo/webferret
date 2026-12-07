//! `extract`'s named-schema parameter: refusals that must happen before any network read.

use std::sync::Arc;

use ferret_config::Config;
use ferret_fetch::Fetcher;
use ferret_mcp::handlers::Failure;
use ferret_mcp::{ExtractParams, WebferretServer};
use ferret_search::SearchService;

fn server() -> WebferretServer {
    let cfg = Config {
        data_dir: std::env::temp_dir().join(format!(
            "ferret-mcp-extract-params-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )),
        cache_enabled: false,
        ..Config::default()
    };
    let search = SearchService::new(Vec::new(), &cfg);
    let fetcher = Fetcher::from_config(&cfg).expect("an HTTP client builds without the network");
    WebferretServer::new(Arc::new(search), Arc::new(fetcher))
}

fn params(value: serde_json::Value) -> ExtractParams {
    serde_json::from_value(value).expect("valid extract params")
}

#[tokio::test]
async fn an_unknown_named_schema_is_refused_with_the_valid_list() {
    let request = params(serde_json::json!({
        "url": "http://127.0.0.1:9/never-fetched",
        "mode": "schema",
        "named_schema": "Widget"
    }));
    match server().extract_json(request).await {
        Err(Failure::InvalidParams { message, .. }) => {
            assert!(message.contains("unknown named_schema"), "{message}");
            assert!(message.contains("Article"), "{message}");
        }
        other => panic!("expected an invalid-params refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn named_schema_requires_mode_schema() {
    let request = params(serde_json::json!({
        "url": "http://127.0.0.1:9/never-fetched",
        "mode": "metadata",
        "named_schema": "Article"
    }));
    match server().extract_json(request).await {
        Err(Failure::InvalidParams { message, .. }) => {
            assert_eq!(message, "named_schema requires mode=schema");
        }
        other => panic!("expected an invalid-params refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn an_unknown_mode_is_a_deserialization_error() {
    let parsed = serde_json::from_value::<ExtractParams>(serde_json::json!({
        "url": "https://e.com",
        "mode": "guess"
    }));
    assert!(parsed.is_err());
}
