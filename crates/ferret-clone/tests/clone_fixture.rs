//! One-page-and-assets clone proof, offline.
//!
//! A fixture `PageSource` provides the rendered HTML; a local TCP server provides the bytes an asset
//! downloader would receive. No managed Chrome and no external network are involved.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ferret_clone::{CloneConfig, Cloner, FixturePageSource, HttpPageSource, PageSource, UrlMap};
use ferret_config::Config;
use ferret_http::HttpClient;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

fn temp_dir(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "ferret-clone-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("temp dir");
    root
}

async fn start_server() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut request = vec![0u8; 4096];
                let Ok(n) = stream.read(&mut request).await else {
                    return;
                };
                let request = String::from_utf8_lossy(&request[..n]);
                let path = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (status, content_type, body): (&str, &str, &[u8]) = match path {
                    "/style.css" => (
                        "200 OK",
                        "text/css",
                        b"body{color:#111}@font-face{src:url(/font.woff2)}",
                    ),
                    "/font.woff2" => ("200 OK", "font/woff2", b"FONT"),
                    "/logo.png" => ("200 OK", "image/png", b"\x89PNG"),
                    _ => ("404 Not Found", "text/plain", b"missing"),
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.write_all(body).await;
            });
        }
    });
    (format!("http://{address}"), handle)
}

fn fixture_pages(origin: &str) -> HashMap<String, String> {
    let mut pages = HashMap::new();
    pages.insert(
        format!("{origin}/"),
        r#"<!doctype html><html><head><title>Home</title><link rel="stylesheet" href="/style.css"></head><body><script>alert(1)</script><h1>home</h1><a href="/docs/start.html">start</a><img src="/logo.png"></body></html>"#.to_string(),
    );
    pages.insert(
        format!("{origin}/docs/start.html"),
        r#"<!doctype html><html><head><title>Start</title></head><body><h1>start</h1><a href="/">home</a></body></html>"#.to_string(),
    );
    pages
}

#[tokio::test]
async fn clone_writes_pages_and_assets_without_script() {
    let out = temp_dir("run");
    let (origin, server) = start_server().await;
    let seed = Url::parse(&format!("{origin}/")).expect("seed");
    let source = FixturePageSource::new(fixture_pages(&origin));
    let mut config = CloneConfig::new(&out);
    config.respect_robots = false;
    config.follow_sitemap = false;
    config.resume = false;
    config.persist = false;
    let http = HttpClient::new(&Config::default()).expect("http client");
    let cloner = Cloner::new(seed, config, Arc::new(source) as Arc<dyn PageSource>, http);
    let result = cloner.run().await.expect("clone");
    server.abort();

    let mirror = result.mirror.clone();
    let index = std::fs::read_to_string(mirror.join("index.html")).expect("index");
    assert!(index.contains("<h1>home</h1>"), "{index}");
    assert!(!index.contains("<script"), "{index}");
    assert!(index.contains("_ferret/127.0.0.1/style.css"), "{index}");
    assert!(index.contains("_ferret/127.0.0.1/logo.png"), "{index}");
    assert!(mirror.join("docs/start.html/index.html").is_file());
    assert!(mirror.join("_ferret/127.0.0.1/style.css").is_file());
    assert!(mirror.join("_ferret/127.0.0.1/logo.png").is_file());
    assert!(mirror.join("_ferret/127.0.0.1/font.woff2").is_file());
    assert_eq!(result.stats.pages, 2);
    assert_eq!(result.stats.page_paths, 2);
    assert_eq!(result.stats.pages_linked, 0);
    assert!(result.stats.assets >= 3, "{:?}", result.stats);
    let _ = std::fs::remove_dir_all(out);
}

#[tokio::test]
async fn a_second_run_skips_visited_pages() {
    let out = temp_dir("resume");
    let (origin, server) = start_server().await;
    let seed = Url::parse(&format!("{origin}/")).expect("seed");
    let http = HttpClient::new(&Config::default()).expect("http client");

    let mut config = CloneConfig::new(&out);
    config.respect_robots = false;
    config.follow_sitemap = false;
    config.resume = true;
    config.persist = true;
    let first = Cloner::new(
        seed.clone(),
        config.clone(),
        Arc::new(FixturePageSource::new(fixture_pages(&origin))) as Arc<dyn PageSource>,
        http.clone(),
    )
    .run()
    .await
    .expect("first");
    assert!(first.stats.pages >= 2);

    let second = Cloner::new(
        seed,
        config,
        Arc::new(FixturePageSource::new(fixture_pages(&origin))) as Arc<dyn PageSource>,
        http,
    )
    .run()
    .await
    .expect("second");
    server.abort();
    assert_eq!(second.stats.pages, 0, "visited pages must not be refetched");
    let _ = std::fs::remove_dir_all(out);
}

#[tokio::test]
async fn mobile_and_noscript_options_reach_the_written_page() {
    let out = temp_dir("options");
    let seed = Url::parse("https://example.com/").expect("seed");
    let mut pages = HashMap::new();
    pages.insert(
        "https://example.com/".to_string(),
        r#"<!doctype html><html><head><title>x</title></head><body><noscript><p>fallback</p></noscript><font size="2">legacy</font></body></html>"#.to_string(),
    );
    let mut config = CloneConfig::new(&out);
    config.respect_robots = false;
    config.follow_sitemap = false;
    config.resume = false;
    config.persist = false;
    config.keep_noscript = true;
    config.mobile_readable = true;
    let http = HttpClient::new(&Config::default()).expect("http");
    let result = Cloner::new(
        seed,
        config,
        Arc::new(FixturePageSource::new(pages)) as Arc<dyn PageSource>,
        http,
    )
    .run()
    .await
    .expect("clone");
    let index = std::fs::read_to_string(result.mirror.join("index.html")).expect("index");
    assert!(index.contains("fallback"), "{index}");
    assert!(!index.to_ascii_lowercase().contains("<noscript"), "{index}");
    assert!(index.contains("id=\"ferret-mobile\""), "{index}");
    let _ = std::fs::remove_dir_all(out);
}

#[tokio::test]
async fn a_consent_overlay_is_removed_by_default() {
    let out = temp_dir("overlay");
    let seed = Url::parse("https://example.com/").expect("seed");
    let mut pages = HashMap::new();
    pages.insert(
        "https://example.com/".to_string(),
        r#"<!doctype html><html><head><title>x</title></head><body class="modal-open" style="overflow:hidden"><div id="__consent" class="md-consent"><div class="md-consent__overlay"></div><a href="/privacy/">Accept</a></div><article>readable</article></body></html>"#.to_string(),
    );
    let mut config = CloneConfig::new(&out);
    config.respect_robots = false;
    config.follow_sitemap = false;
    config.resume = false;
    config.persist = false;
    let http = HttpClient::new(&Config::default()).expect("http");
    let result = Cloner::new(
        seed,
        config,
        Arc::new(FixturePageSource::new(pages)) as Arc<dyn PageSource>,
        http,
    )
    .run()
    .await
    .expect("clone");
    let index = std::fs::read_to_string(result.mirror.join("index.html")).expect("index");
    assert!(!index.contains("id=\"__consent\""), "{index}");
    assert!(!index.contains("modal-open"), "{index}");
    assert!(
        !index.to_ascii_lowercase().contains("overflow:hidden"),
        "{index}"
    );
    assert!(index.contains("readable"), "{index}");
    assert!(index.contains("ferret-overlays"), "{index}");
    assert!(result.stats.overlays_removed >= 1);
    let _ = std::fs::remove_dir_all(out);
}

#[tokio::test]
async fn keep_overlays_preserves_the_markup() {
    let out = temp_dir("keep-overlay");
    let seed = Url::parse("https://example.com/").expect("seed");
    let mut pages = HashMap::new();
    pages.insert(
        "https://example.com/".to_string(),
        r#"<!doctype html><html><head><title>x</title></head><body><div id="__consent" class="md-consent">consent</div></body></html>"#.to_string(),
    );
    let mut config = CloneConfig::new(&out);
    config.respect_robots = false;
    config.follow_sitemap = false;
    config.resume = false;
    config.persist = false;
    config.remove_overlays = false;
    let http = HttpClient::new(&Config::default()).expect("http");
    let result = Cloner::new(
        seed,
        config,
        Arc::new(FixturePageSource::new(pages)) as Arc<dyn PageSource>,
        http,
    )
    .run()
    .await
    .expect("clone");
    let index = std::fs::read_to_string(result.mirror.join("index.html")).expect("index");
    assert!(index.contains("id=\"__consent\""), "{index}");
    let _ = std::fs::remove_dir_all(out);
}

#[tokio::test]
async fn a_page_over_the_budget_is_kept_for_the_next_run() {
    let out = temp_dir("budget");
    let (origin, server) = start_server().await;
    let seed = Url::parse(&format!("{origin}/")).expect("seed");
    let http = HttpClient::new(&Config::default()).expect("http client");

    let mut config = CloneConfig::new(&out);
    config.respect_robots = false;
    config.follow_sitemap = false;
    config.resume = true;
    config.persist = true;
    config.max_pages = 1;
    let first = Cloner::new(
        seed.clone(),
        config.clone(),
        Arc::new(FixturePageSource::new(fixture_pages(&origin))) as Arc<dyn PageSource>,
        http.clone(),
    )
    .run()
    .await
    .expect("first");
    assert_eq!(first.stats.pages, 1);

    config.max_pages = 0;
    let second = Cloner::new(
        seed,
        config,
        Arc::new(FixturePageSource::new(fixture_pages(&origin))) as Arc<dyn PageSource>,
        http,
    )
    .run()
    .await
    .expect("second");
    server.abort();
    assert_eq!(second.stats.pages, 1, "the reserved page was not resumed");
    let _ = std::fs::remove_dir_all(out);
}

#[tokio::test]
async fn a_cancelled_run_saves_pending_work() {
    let out = temp_dir("cancel");
    let (origin, server) = start_server().await;
    let seed = Url::parse(&format!("{origin}/")).expect("seed");
    let http = HttpClient::new(&Config::default()).expect("http client");
    let mut config = CloneConfig::new(&out);
    config.respect_robots = false;
    config.follow_sitemap = false;
    config.resume = false;
    config.persist = true;
    let cloner = Cloner::new(
        seed,
        config,
        Arc::new(FixturePageSource::new(fixture_pages(&origin))) as Arc<dyn PageSource>,
        http,
    );
    let cancel = cloner.cancel_token();
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let result = cloner.run().await.expect("cancelled run");
    server.abort();
    assert_eq!(result.stats.pages, 0);
    assert!(
        out.join("127.0.0.1/_ferret/state.json").is_file(),
        "the pending frontier was not saved"
    );
    let _ = std::fs::remove_dir_all(out);
}

#[tokio::test]
async fn the_http_page_source_reads_a_fixture_page() {
    let (origin, server) = start_server().await;
    let seed = Url::parse(&format!("{origin}/")).expect("seed");
    let http = HttpClient::new(&Config::default()).expect("http");
    let source = HttpPageSource::new(http);
    // The test server only answers assets, so this proves the non-HTML path is named rather than
    // silently treated as a page.
    let error = source.render(&seed).await.expect_err("404 is not a page");
    assert!(
        matches!(error, ferret_clone::PageError::Status(404)),
        "{error}"
    );
    server.abort();
}

#[test]
fn the_url_map_is_reachable_from_the_crate_root() {
    assert_eq!(
        UrlMap::parse_seed("example.com").expect("seed").as_str(),
        "https://example.com/"
    );
    let _ = Path::new(".");
}
