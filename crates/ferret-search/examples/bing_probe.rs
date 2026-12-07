//! Measure what an engine actually answers, through the real adapter and parser.
//!
//! This exists because the first profile sweep in `m1-engine-sessions` counted
//! `b_algo` substrings in the raw HTML and concluded from CSS class names that one
//! configuration was working. It then "confirmed" that conclusion by finding ten
//! results about 納豆 for a Postgres query. Neither number meant anything.
//!
//! So the metric here is the only one that does: issue the reference's query shape,
//! parse the page the way the adapter parses it, and count the results that share
//! enough with the query to survive the orchestrator's guard. A SERP that yields ten
//! results and none of them on-topic is a block, not a win.
//!
//!     cargo run -q -p ferret-search --example bing_probe -- [profile] [platform] [flags]
//!
//!     fresh        a new session per query — the shape a one-shot CLI produces, and
//!                  the only honest way to measure what one search gets
//!     q=word_list words are spaces; overrides the built-in query set
//!     dump=FILE    write the last response body here
//!     fp           print the TLS/HTTP2 fingerprint instead of searching
//!
//! Three findings came out of running this, all recorded in
//! `openspec/changes/archive/*-m1a-engine-query-shape/design.md`:
//!
//! 1. The query string decides the locale. Without `setlang=en&form=QBRE` every
//!    query came back as unrelated pages localised to the caller's IP region.
//! 2. A pinned profile can go stale. `chrome142` + `windows` is what the reference
//!    uses, and it is answered with decoys; `chrome149` is not.
//! 3. One query per process is the discriminating measurement. A reused session
//!    hides both problems, because by the second query the session is trusted.

use std::time::{Duration, Instant};

use ferret_search::BING_WARMUP;
use ferret_search::engines::bing::{parse_results, search_url};
use ferret_search::score::lexical_alignment;
use ferret_tls::{BrowserProfile, ClaimedPlatform, Session, SessionSpec};

/// English technical queries whose answers are stable. If the origin serves pages
/// about natto or TikTok, alignment is zero and the block is visible.
const QUERIES: &[&str] = &[
    "postgres logical replication",
    "tokio select macro",
    "rust trait object",
    "sqlite wal mode",
    "nginx reverse proxy websocket",
    "docker compose healthcheck",
];

/// The same threshold the orchestrator applies per result.
const ON_TOPIC: f64 = 0.15;

#[tokio::main]
async fn main() {
    // Session diagnostics are `tracing::debug`; without a subscriber the answer to
    // "did the warm-up complete" is invisible, which is how a swallowed failure
    // becomes a mysterious block.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("ferret_tls=debug")),
        )
        .with_writer(std::io::stderr)
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let profile = args
        .first()
        .and_then(|s| BrowserProfile::parse(s))
        .unwrap_or(BrowserProfile::Chrome149);
    let platform = args
        .get(1)
        .and_then(|s| ClaimedPlatform::parse(s))
        .unwrap_or_else(ClaimedPlatform::default_claim);
    let fresh = args.iter().any(|a| a == "fresh");
    let dump = args.iter().find_map(|a| a.strip_prefix("dump="));
    let custom: Vec<String> = args
        .iter()
        .filter_map(|a| a.strip_prefix("q="))
        .map(|q| q.replace('_', " "))
        .collect();
    let queries: Vec<&str> = if custom.is_empty() {
        QUERIES.to_vec()
    } else {
        custom.iter().map(String::as_str).collect()
    };

    let spec = SessionSpec {
        engine: "bing",
        warmup_url: Some(BING_WARMUP),
        headers: vec![("Accept-Language", "en-US,en;q=0.9")],
        max_bytes: 5 * 1024 * 1024,
        timeout: Duration::from_secs(10),
        profile,
        platform,
        proxy: None,
        no_proxy: None,
    };

    if args.iter().any(|a| a == "fp") {
        // Does the emulation actually take effect? Ask a service that reports the TLS
        // and HTTP/2 fingerprints instead of assuming.
        let response = Session::new(SessionSpec {
            warmup_url: None,
            ..spec.clone()
        })
        .expect("client builds")
        .get("https://tls.peet.ws/api/all", &[])
        .await
        .expect("fingerprint service answers");
        let v: serde_json::Value = serde_json::from_str(&response.text()).expect("json");
        println!("ja3 = {}", v["tls"]["ja3_hash"]);
        println!("ja4 = {}", v["tls"]["ja4"]);
        println!("h2  = {}", v["http2"]["akamai_fingerprint_hash"]);
        return;
    }

    println!(
        "profile={} platform={} session={}",
        profile.as_str(),
        platform_name(platform),
        if fresh { "per-query" } else { "reused" }
    );

    let mut session = Session::new(spec.clone()).expect("client builds");
    let (mut parsed, mut on_topic, mut empty) = (0usize, 0usize, 0usize);

    for query in queries {
        if fresh {
            session = Session::new(spec.clone()).expect("client builds");
        }
        let url = search_url(query, None);
        let started = Instant::now();
        let response = match session
            .get(&url, &[("Accept-Language", "en-US,en;q=0.9")])
            .await
        {
            Ok(r) => r,
            Err(e) => {
                println!("{query:<32} transport error: {e}");
                empty += 1;
                continue;
            }
        };
        let body = response.text();
        if let Some(path) = dump {
            let _ = std::fs::write(path, &body);
        }
        let results = parse_results(&body, 10);
        let hits = results
            .iter()
            .filter(|r| lexical_alignment(query, &r.title, &r.snippet) >= ON_TOPIC)
            .count();
        if hits == 0 {
            empty += 1;
        }
        parsed += results.len();
        on_topic += hits;
        println!(
            "{query:<32} http={} {:<4}ms parsed={:<3} on_topic={:<3} first={}",
            response.status,
            started.elapsed().as_millis(),
            results.len(),
            hits,
            results
                .first()
                .map(|r| truncate(&r.title, 40))
                .unwrap_or_else(|| "-".to_string())
        );
    }

    println!();
    println!("parsed={parsed} on_topic={on_topic} queries_with_nothing={empty}");
}

fn platform_name(p: ClaimedPlatform) -> &'static str {
    match p {
        ClaimedPlatform::Linux => "linux",
        ClaimedPlatform::MacOs => "macos",
        ClaimedPlatform::Windows => "windows",
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    s.chars().take(n).collect::<String>() + "…"
}
