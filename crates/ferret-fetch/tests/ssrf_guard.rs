//! The fetch path's SSRF behaviour, end to end and offline.
//!
//! Two claims, both of which have to hold for a caller that never touches the network:
//!
//! * a URL whose **name** is a metadata alias is refused before any request, and
//! * a URL whose **address** is blocked is refused once resolved.
//!
//! The first is asserted here without a resolver because the literal guard runs first and returns
//! before DNS. The second is covered by `ssrf`'s own unit tests with an injected resolver, because
//! relying on a real DNS record for a security property would make the test pass or fail with the
//! weather.

use ferret_config::Config;
use ferret_fetch::{FetchRequest, Fetcher};

fn config(name: &str) -> Config {
    let dir = std::env::temp_dir().join(format!("ferret-fetch-ssrf-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::load_with(&Default::default(), None).expect("config");
    cfg.data_dir = dir;
    // No cache: this is about the guard, and a served row would answer a question nobody asked.
    cfg.cache_enabled = false;
    cfg
}

#[tokio::test]
async fn a_metadata_alias_is_refused_before_the_network() {
    let cfg = config("metadata");
    let http = ferret_http::HttpClient::new(&cfg).expect("client");
    let fetcher = Fetcher::new(http, &cfg);

    let outcome = fetcher
        .fetch(
            "http://metadata.google.internal/computeMetadata/v1/",
            &FetchRequest::default(),
        )
        .await;

    let failure = outcome.failure.expect("refused");
    assert_eq!(failure.code, ferret_core::ErrorCode::SsrfBlocked);
    assert_eq!(
        outcome.payload.error.as_deref(),
        Some("ssrf_metadata"),
        "the machine code a caller keys on"
    );
    assert!(outcome.payload.fetch_failed.is_some());
}

#[tokio::test]
async fn a_link_local_address_is_refused_even_with_the_private_lan_opt_in() {
    let mut cfg = config("link-local");
    cfg.fetch_allow_private = true;
    let http = ferret_http::HttpClient::new(&cfg).expect("client");
    let fetcher = Fetcher::new(http, &cfg);

    // 169.254/16 is never a legitimate fetch target: it is where instance metadata lives.
    let outcome = fetcher
        .fetch(
            "http://169.254.169.254/latest/meta-data/",
            &FetchRequest::default(),
        )
        .await;
    let failure = outcome.failure.expect("refused");
    assert_eq!(failure.code, ferret_core::ErrorCode::SsrfBlocked);
}

#[tokio::test]
async fn loopback_still_works_because_local_development_is_the_promise() {
    let cfg = config("loopback");
    let http = ferret_http::HttpClient::new(&cfg).expect("client");
    let fetcher = Fetcher::new(http, &cfg);

    // Nothing is listening, so the fetch fails — but it fails *at the socket*, not at the guard,
    // which is the distinction being asserted: a loopback target must get through.
    let outcome = fetcher
        .fetch("http://127.0.0.1:1/", &FetchRequest::default())
        .await;
    let code = outcome.failure.map(|f| f.code);
    assert_ne!(
        code,
        Some(ferret_core::ErrorCode::SsrfBlocked),
        "loopback is the documented local-dev case"
    );
}

#[tokio::test]
async fn a_scheme_that_is_not_http_is_refused() {
    let cfg = config("scheme");
    let http = ferret_http::HttpClient::new(&cfg).expect("client");
    let fetcher = Fetcher::new(http, &cfg);
    let outcome = fetcher
        .fetch("file:///etc/passwd", &FetchRequest::default())
        .await;
    // `url::Url::parse` succeeds for `file:`, so the literal guard is what refuses it.
    let failure = outcome.failure.expect("refused");
    assert_eq!(failure.code, ferret_core::ErrorCode::SsrfBlocked);
    assert_eq!(outcome.payload.error.as_deref(), Some("ssrf_bad_protocol"));
}
