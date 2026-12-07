//! Sitemap-seeded and URL-only crawls, against a local server.
//!
//! These are integration tests on purpose: the parts that matter here are the interaction
//! between discovery, the frontier and the answer shape, and a stubbed fetcher would not exercise
//! the HTTP rung or the XML path. The server is loopback, so the suite stays offline.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::thread;

use ferret_config::Config;
use ferret_fetch::Fetcher;
use ferret_fetch::crawl::{self, CrawlRequest, Strategy};

/// A loopback HTTP server with one handler: path in, `(content_type, body)` out.
fn serve<F>(handler: F) -> (SocketAddr, thread::JoinHandle<()>)
where
    F: Fn(&str) -> Option<(&'static str, String)> + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handler = Arc::new(handler);
    let join = thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let handler = Arc::clone(&handler);
            thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 8192];
                let read = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..read]);
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (status, content_type, body) = match handler(&path) {
                    Some((content_type, body)) => ("200 OK", content_type, body),
                    None => ("404 Not Found", "text/plain", "not found".to_string()),
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    (addr, join)
}

fn fetcher() -> Fetcher {
    let data_dir = std::env::temp_dir().join(format!(
        "ferret-crawl-strategies-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let cfg = Config {
        data_dir,
        cache_enabled: false,
        // The gate has its own unit test; here it only needs to not slow the suite down.
        crawl_delay_ms: 0,
        crawl_concurrency: 2,
        ..Config::default()
    };
    Fetcher::from_config(&cfg).expect("an HTTP client builds without the network")
}

fn site() -> (SocketAddr, thread::JoinHandle<()>) {
    // The port is needed inside the bodies, so bind first and build the handler around it.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let base = format!("http://{addr}");
    let handler = move |path: &str| -> Option<(&'static str, String)> {
        Some(match path {
            "/robots.txt" => (
                "text/plain",
                format!("User-agent: *\nAllow: /\nSitemap: {base}/sitemap.xml\n"),
            ),
            "/sitemap.xml" => (
                "application/xml",
                format!(
                    "<?xml version=\"1.0\"?><urlset>\
                     <url><loc>{base}/a</loc><lastmod>2026-05-02</lastmod></url>\
                     <url><loc>{base}/b</loc><lastmod>2026-05-01</lastmod></url>\
                     </urlset>"
                ),
            ),
            "/" => (
                "text/html",
                "<html><body><a href=\"/c\">c</a></body></html>".into(),
            ),
            "/a" => (
                "text/html",
                "<html><body><a href=\"/c\">c</a><a href=\"/d\">d</a></body></html>".into(),
            ),
            "/b" => (
                "text/html",
                "<html><body>no links here</body></html>".into(),
            ),
            "/c" => ("text/html", "<html><body>page c</body></html>".into()),
            "/d" => ("text/html", "<html><body>page d</body></html>".into()),
            _ => return None,
        })
    };
    let handler = Arc::new(handler);
    let join = thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let handler = Arc::clone(&handler);
            thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 8192];
                let read = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..read]);
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (status, content_type, body) = match handler(&path) {
                    Some((content_type, body)) => ("200 OK", content_type, body),
                    None => ("404 Not Found", "text/plain", "not found".to_string()),
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    (addr, join)
}

#[tokio::test]
async fn a_sitemap_crawl_seeds_from_the_site_and_reads_the_pages() {
    let (addr, _join) = site();
    let fetcher = fetcher();
    let mut request = CrawlRequest::new(format!("http://{addr}/"));
    request.strategy = Strategy::Sitemap;
    request.max_depth = 0;
    request.max_pages = 10;

    let result = crawl::run(&fetcher, &request).await;
    let pages: Vec<&str> = result
        .output
        .pages
        .iter()
        .map(|page| page.url.as_str())
        .collect();
    assert_eq!(
        pages,
        vec![
            format!("http://{addr}"),
            format!("http://{addr}/a"),
            format!("http://{addr}/b"),
        ],
        "the seed, then the freshest sitemap entry first"
    );
    assert_eq!(result.output.sitemap_found, Some(true));
    assert_eq!(result.output.crawled, 3);
}

#[tokio::test]
async fn a_map_answers_with_urls_and_no_page_bodies() {
    let (addr, _join) = site();
    let fetcher = fetcher();
    let mut request = CrawlRequest::new(format!("http://{addr}/"));
    request.strategy = Strategy::Map;
    request.max_depth = 1;
    request.max_pages = 10;

    let result = crawl::run(&fetcher, &request).await;
    assert!(result.output.pages.is_empty(), "map returns no bodies");
    let urls = result.output.urls.as_ref().expect("map returns urls");
    for expected in [
        format!("http://{addr}"),
        format!("http://{addr}/a"),
        format!("http://{addr}/b"),
        format!("http://{addr}/c"),
        format!("http://{addr}/d"),
    ] {
        assert!(urls.contains(&expected), "missing {expected} in {urls:?}");
    }
    assert_eq!(result.output.sitemap_found, Some(true));
    assert_eq!(result.output.total_found, urls.len() as i64);
}

#[tokio::test]
async fn an_auto_crawl_falls_back_to_links_when_no_sitemap_answers() {
    let (addr, _join) = serve(|path: &str| {
        Some(match path {
            "/" => (
                "text/html",
                "<html><body><a href=\"/one\">one</a></body></html>".into(),
            ),
            "/one" => ("text/html", "<html><body>one</body></html>".into()),
            _ => return None,
        })
    });
    let fetcher = fetcher();
    let mut request = CrawlRequest::new(format!("http://{addr}/"));
    request.strategy = Strategy::Auto;
    request.max_depth = 1;
    request.max_pages = 10;

    let result = crawl::run(&fetcher, &request).await;
    let pages: Vec<&str> = result
        .output
        .pages
        .iter()
        .map(|page| page.url.as_str())
        .collect();
    assert!(pages.contains(&format!("http://{addr}").as_str()));
    assert!(pages.contains(&format!("http://{addr}/one").as_str()));
    // `auto` does not report `sitemap_found`: the field is about the strategies that require one.
    assert_eq!(result.output.sitemap_found, None);
}
