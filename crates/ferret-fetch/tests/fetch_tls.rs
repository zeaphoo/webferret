//! The TLS-impersonation rung, against a loopback origin.
//!
//! No external egress: the point is that the rung exists, carries the request, and comes back on
//! the wire as `tls-impersonation` — not that a particular host accepts the fingerprint.

use std::io::{Read, Write};
use std::net::TcpListener;

use ferret_config::{Config, TlsTier};
use ferret_core::FetchMethod;
use ferret_fetch::{FetchRequest, Fetcher};

fn origin() -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let body = "<html><head><title>tls</title></head><body>\
                        <p>A page with enough prose to look like content rather than a shell. \
                        It continues for a sentence or two, which is all the probe wants.</p>\
                        </body></html>";
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });
    (format!("http://{addr}/"), handle)
}

fn config(mode: TlsTier) -> Config {
    Config {
        cache_enabled: false,
        fetch_tls: mode,
        http_timeout_ms: 5_000,
        data_dir: std::env::temp_dir().join(format!(
            "ferret-fetch-tls-it-{}-{}",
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
async fn mode_on_serves_through_the_impersonating_client() {
    let (url, _server) = origin();
    let fetcher = Fetcher::from_config(&config(TlsTier::On)).expect("fetcher");
    let outcome = fetcher.fetch(&url, &FetchRequest::default()).await;
    assert!(outcome.is_ok(), "{:?}", outcome.failure);
    assert_eq!(
        outcome.payload.fetch_method,
        Some(FetchMethod::TlsImpersonation),
        "the rung that served the bytes is reported"
    );
    assert!(outcome.payload.markdown.contains("enough prose"));
}

/// With the tier off, the same origin is served by plain HTTP: the rung is opt-in.
#[tokio::test]
async fn mode_off_serves_through_plain_http() {
    let (url, _server) = origin();
    let fetcher = Fetcher::from_config(&config(TlsTier::Off)).expect("fetcher");
    let outcome = fetcher.fetch(&url, &FetchRequest::default()).await;
    assert!(outcome.is_ok(), "{:?}", outcome.failure);
    assert_eq!(
        outcome.payload.fetch_method,
        Some(FetchMethod::Http),
        "the TLS rung must not run when it is off"
    );
}
