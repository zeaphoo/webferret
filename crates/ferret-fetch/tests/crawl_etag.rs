//! Conditional revalidation during a crawl, against a loopback server.
//!
//! The interesting path is the second run: the page is stored, its row expires, the crawler sends
//! `If-None-Match`, the origin answers `304`, and the stored copy is reused instead of downloaded.
//! A server that records both the request count and the 304 count is the only way to tell that
//! apart from "the cache served it" or "the page was fetched again".

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use ferret_config::Config;
use ferret_fetch::Fetcher;
use ferret_fetch::crawl::{self, CrawlRequest};

#[derive(Default)]
struct State {
    page_requests: usize,
    not_modified: usize,
}

fn serve(state: Arc<Mutex<State>>) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let state = Arc::clone(&state);
            thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 8192];
                let read = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..read]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let response = match path.as_str() {
                    "/robots.txt" => reply("200 OK", "text/plain", "User-agent: *\nAllow: /\n"),
                    "/page.html" => {
                        let mut state = state.lock().unwrap();
                        state.page_requests += 1;
                        let conditional = request
                            .lines()
                            .any(|line| line.eq_ignore_ascii_case("if-none-match: \"v1\""));
                        if conditional {
                            state.not_modified += 1;
                            drop(state);
                            "HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                .to_string()
                        } else {
                            drop(state);
                            reply_with_etag(
                                "200 OK",
                                "text/html",
                                "<html><head><title>Page</title></head><body><p>A stable body.</p></body></html>",
                                "v1",
                            )
                        }
                    }
                    _ => reply("404 Not Found", "text/plain", "not found"),
                };
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    addr
}

fn reply(status: &str, content_type: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn reply_with_etag(status: &str, content_type: &str, body: &str, etag: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nETag: \"{etag}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn fetcher() -> Fetcher {
    let data_dir = std::env::temp_dir().join(format!(
        "ferret-crawl-etag-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let cfg = Config {
        data_dir,
        cache_enabled: true,
        // Zero TTL makes the second run revalidate instead of serving the row outright; the
        // timestamp has second resolution, so the test waits one tick below.
        cache_ttl_content: 0,
        crawl_delay_ms: 0,
        ..Config::default()
    };
    Fetcher::from_config(&cfg).expect("an HTTP client builds without the network")
}

#[tokio::test]
async fn a_second_crawl_revalidates_with_the_stored_etag_and_reuses_the_copy() {
    let state = Arc::new(Mutex::new(State::default()));
    let addr = serve(Arc::clone(&state));
    let fetcher = fetcher();
    let url = format!("http://{addr}/page.html");
    let mut request = CrawlRequest::new(&url);
    request.max_depth = 0;
    request.max_pages = 1;

    let first = crawl::run(&fetcher, &request).await;
    assert_eq!(first.output.pages.len(), 1);
    assert!(
        first.output.pages[0].markdown.contains("A stable body"),
        "first read: {:?}",
        first.output.pages[0].markdown
    );
    let row = fetcher
        .store()
        .expect("cache enabled")
        .get_crawl_etag(&url)
        .expect("read validators")
        .expect("the ETag was stored");
    assert_eq!(row.etag.as_deref(), Some("\"v1\""));
    assert_eq!(state.lock().unwrap().page_requests, 1);

    // Let the second-resolution expiry pass so the second run must revalidate.
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;

    let second = crawl::run(&fetcher, &request).await;
    assert_eq!(
        state.lock().unwrap().page_requests,
        2,
        "the second run reached the origin"
    );
    assert_eq!(
        state.lock().unwrap().not_modified,
        1,
        "and it was a conditional request the origin answered 304 to"
    );
    assert_eq!(second.output.pages.len(), 1, "the stored copy was reused");
    assert!(second.output.pages[0].markdown.contains("A stable body"));
    assert_eq!(second.output.crawled, 1);

    // A forced re-read must not send the validator: the caller asked for the page.
    let mut forced = request.clone();
    forced.force_refresh = true;
    let third = crawl::run(&fetcher, &forced).await;
    assert_eq!(state.lock().unwrap().page_requests, 3);
    assert_eq!(
        state.lock().unwrap().not_modified,
        1,
        "no validator was sent"
    );
    assert!(third.output.pages[0].markdown.contains("A stable body"));
}
