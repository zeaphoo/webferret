//! `fetch`'s view and mode: the refusals and the cache-only miss, all offline.

use std::sync::Arc;

use ferret_config::Config;
use ferret_fetch::Fetcher;
use ferret_mcp::handlers::Failure;
use ferret_mcp::{FetchParams, WebferretServer};
use ferret_search::SearchService;

fn server(cache: bool) -> WebferretServer {
    let cfg = Config {
        data_dir: std::env::temp_dir().join(format!(
            "ferret-mcp-fetch-params-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            cache
        )),
        cache_enabled: cache,
        ..Config::default()
    };
    let search = SearchService::new(Vec::new(), &cfg);
    let fetcher = Fetcher::from_config(&cfg).expect("an HTTP client builds without the network");
    WebferretServer::new(Arc::new(search), Arc::new(fetcher))
}

fn params(value: serde_json::Value) -> FetchParams {
    serde_json::from_value(value).expect("valid fetch params")
}

#[tokio::test]
async fn an_unknown_mode_is_a_deserialization_error() {
    let parsed = serde_json::from_value::<FetchParams>(serde_json::json!({
        "url": "https://e.com",
        "mode": "turbo"
    }));
    assert!(parsed.is_err());
}

#[tokio::test]
async fn stealth_is_refused_with_a_reason_and_never_dials() {
    let request = params(serde_json::json!({
        "url": "http://127.0.0.1:9/never-fetched",
        "mode": "stealth"
    }));
    match server(false).fetch_json(request).await {
        Err(Failure::InvalidParams { message, .. }) => {
            assert!(message.contains("mode=stealth"), "{message}");
            assert!(message.contains("render_js"), "{message}");
        }
        other => panic!("expected an invalid-params refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn cache_only_on_an_empty_store_is_a_cache_miss_not_a_fetch() {
    let request = params(serde_json::json!({
        "url": "http://127.0.0.1:9/never-fetched",
        "mode": "cache"
    }));
    let reply = server(false)
        .fetch_json(request)
        .await
        .expect("valid input");
    assert!(reply.is_error);
    assert_eq!(reply.value["error"], serde_json::json!("cache_miss"));
    assert_eq!(reply.value["stage"], serde_json::json!("fetch"));
}
