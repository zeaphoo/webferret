//! Proxying page traffic: the HTTP rung, the TLS rung, and the loopback bypass.
//!
//! A local forward proxy and a local origin make this offline. The page URL uses a `.invalid` host,
//! so a fetch that skipped the proxy could not succeed at all.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ferret_config::{Config, TlsTier};
use ferret_core::FetchMethod;
use ferret_fetch::{FetchRequest, Fetcher};

const PAGE: &str = "<html><head><title>proxied</title></head><body>\
                    <p>A page with enough prose to look like content rather than a shell. \
                    It continues for a sentence or two, which is all the probe wants.</p>\
                    </body></html>";

fn response(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
}

/// A forward proxy that answers every request itself and counts them.
fn forward_proxy() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let count = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&count);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let counter = Arc::clone(&counter);
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 8192];
                let _ = stream.read(&mut buf);
                counter.fetch_add(1, Ordering::Relaxed);
                let _ = stream.write_all(response(PAGE).as_bytes());
            });
        }
    });
    (format!("http://{addr}"), count)
}

/// A plain origin, for the bypass test.
fn origin() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let count = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&count);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let counter = Arc::clone(&counter);
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 8192];
                let _ = stream.read(&mut buf);
                counter.fetch_add(1, Ordering::Relaxed);
                let _ = stream.write_all(response(PAGE).as_bytes());
            });
        }
    });
    (format!("http://{addr}/"), count)
}

fn config(proxy: Option<String>, tls: TlsTier) -> Config {
    Config {
        cache_enabled: false,
        proxy_url: proxy,
        fetch_tls: tls,
        http_timeout_ms: 5_000,
        data_dir: std::env::temp_dir().join(format!(
            "ferret-fetch-proxy-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )),
        ..Config::default()
    }
}

#[tokio::test]
async fn the_http_rung_uses_the_configured_proxy() {
    let (proxy, seen) = forward_proxy();
    let fetcher = Fetcher::from_config(&config(Some(proxy), TlsTier::Off)).expect("fetcher");
    let outcome = fetcher
        .fetch("http://proxy-target.invalid/page", &FetchRequest::default())
        .await;
    assert!(outcome.is_ok(), "{:?}", outcome.failure);
    assert_eq!(outcome.payload.fetch_method, Some(FetchMethod::Http));
    assert!(outcome.payload.markdown.contains("enough prose"));
    assert_eq!(seen.load(Ordering::Relaxed), 1, "the proxy served the page");
}

#[tokio::test]
async fn the_tls_rung_uses_the_configured_proxy() {
    let (proxy, seen) = forward_proxy();
    let fetcher = Fetcher::from_config(&config(Some(proxy), TlsTier::On)).expect("fetcher");
    let outcome = fetcher
        .fetch("http://proxy-target.invalid/page", &FetchRequest::default())
        .await;
    assert!(outcome.is_ok(), "{:?}", outcome.failure);
    assert_eq!(
        outcome.payload.fetch_method,
        Some(FetchMethod::TlsImpersonation)
    );
    assert_eq!(seen.load(Ordering::Relaxed), 1, "the proxy served the page");
}

/// Loopback never leaves the machine through a proxy: the default bypass list is load-bearing for
/// every local server, including the ones these tests use.
#[tokio::test]
async fn loopback_bypasses_the_proxy() {
    let (proxy, proxied) = forward_proxy();
    let (origin, direct) = origin();
    let fetcher = Fetcher::from_config(&config(Some(proxy), TlsTier::Off)).expect("fetcher");
    let outcome = fetcher.fetch(&origin, &FetchRequest::default()).await;
    assert!(outcome.is_ok(), "{:?}", outcome.failure);
    assert_eq!(direct.load(Ordering::Relaxed), 1, "the origin served it");
    assert_eq!(proxied.load(Ordering::Relaxed), 0, "the proxy was bypassed");
}
