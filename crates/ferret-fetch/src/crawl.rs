//! The `crawl` tool: a bounded, polite traversal of one origin.
//!
//! What is here: BFS, DFS, sitemap and map strategies; depth and page bounds; include and
//! exclude patterns; canonical dedup; `robots.txt` with crawl delays; a per-origin request gate;
//! link edges; and a URL-only answer for `map`.
//!
//! `docs/spec/sitemaps.md` and `docs/spec/crawl.md` are the written forms. Two properties are
//! worth stating in code because tests pin them:
//!
//! 1. **A wave is bounded by both the concurrency and the page budget.** A crawl must never
//!    overshoot `max_pages` because two requests were in flight.
//! 2. **The gate spaces request *starts*, not completions.** Concurrency overlaps slow responses
//!    without turning a polite crawl into a burst; a `Crawl-delay` raises the gate, never lowers it.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferret_core::types::crawl::{CrawlLink, CrawlOutput, CrawlPage};

use crate::robots::Robots;
use crate::sitemap::{self, SitemapDoc};
use crate::{FetchRequest, Fetcher};

/// How long sitemap discovery may take in total. A site with a large index must not turn a
/// bounded crawl into an unbounded one before the first page is read.
const SITEMAP_DEADLINE: Duration = Duration::from_secs(20);
/// How many sitemap documents are fetched, including index children.
const MAX_SITEMAPS: usize = 10;
/// How many sitemap URLs are accepted before the rest are dropped.
const MAX_SITEMAP_URLS: usize = 5_000;

/// How a frontier is consumed, and where seeds come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Strategy {
    /// Frontier popped from the front: breadth first.
    #[default]
    Bfs,
    /// Frontier popped from the back: depth first.
    Dfs,
    /// Seed from the sitemaps the origin advertises, then breadth-first.
    Sitemap,
    /// Discover URLs only: no page bodies in the answer.
    Map,
    /// Sitemaps when they answer, link traversal otherwise.
    Auto,
}

impl Strategy {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bfs" => Some(Self::Bfs),
            "dfs" => Some(Self::Dfs),
            "sitemap" => Some(Self::Sitemap),
            "map" => Some(Self::Map),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bfs => "bfs",
            Self::Dfs => "dfs",
            Self::Sitemap => "sitemap",
            Self::Map => "map",
            Self::Auto => "auto",
        }
    }
}

/// What a caller asked for.
#[derive(Debug, Clone)]
pub struct CrawlRequest {
    pub url: String,
    pub max_depth: usize,
    pub max_pages: usize,
    pub strategy: Strategy,
    pub include_patterns: Vec<String>,
    pub exclude_patterns: Vec<String>,
    pub extract_links: bool,
    /// Honour `robots.txt`. On by default, as in the reference.
    pub respect_robots: bool,
    pub force_refresh: bool,
}

impl CrawlRequest {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            max_depth: 2,
            max_pages: 20,
            strategy: Strategy::Bfs,
            include_patterns: Vec::new(),
            exclude_patterns: Vec::new(),
            extract_links: false,
            respect_robots: true,
            force_refresh: false,
        }
    }
}

/// Drop the fragment: an anchor is intra-page navigation, not page identity.
pub fn strip_fragment(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut parsed) => {
            parsed.set_fragment(None);
            parsed.to_string()
        }
        Err(_) => url.to_string(),
    }
}

/// The visited-set form: keeps a root slash, drops a trailing slash elsewhere.
pub fn canonical_for_crawl(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut parsed) => {
            parsed.set_fragment(None);
            let path = parsed.path().to_string();
            if path.len() > 1 && path.ends_with('/') {
                parsed.set_path(&path[..path.len() - 1]);
            }
            parsed.to_string()
        }
        Err(_) => url.to_string(),
    }
}

/// The emitted form: no root slash, so `https://x.com` and `https://x.com/` collapse.
pub fn canonical_for_output(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(parsed) => {
            let mut path = parsed.path().to_string();
            if path == "/" {
                path.clear();
            } else if path.len() > 1 && path.ends_with('/') {
                path.pop();
            }
            let query = match parsed.query() {
                Some(q) => format!("?{q}"),
                None => String::new(),
            };
            let authority = parsed
                .host_str()
                .map(|host| match parsed.port() {
                    Some(port) => format!("{host}:{port}"),
                    None => host.to_string(),
                })
                .unwrap_or_default();
            format!("{}://{authority}{path}{query}", parsed.scheme())
        }
        Err(_) => url.to_string(),
    }
}

fn origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_string();
    Some(match parsed.port() {
        Some(port) => format!("{}://{}:{}", parsed.scheme(), host, port),
        None => format!("{}://{}", parsed.scheme(), host),
    })
}

fn matches_patterns(url: &str, include: &[String], exclude: &[String]) -> bool {
    if !include.is_empty() && !include.iter().any(|p| regex_like(p, url)) {
        return false;
    }
    if exclude.iter().any(|p| regex_like(p, url)) {
        return false;
    }
    true
}

/// The reference treats a pattern as a regular expression.
fn regex_like(pattern: &str, url: &str) -> bool {
    match regex::Regex::new(pattern) {
        Ok(re) => re.is_match(url),
        // An unparseable pattern excludes nothing rather than everything: a typo in an
        // exclude pattern should not silently empty a crawl.
        Err(_) => false,
    }
}

/// The result, plus the reasons a caller might want to know about.
#[derive(Debug, Clone)]
pub struct CrawlResult {
    pub output: CrawlOutput,
    pub notice: Option<String>,
}

/// Run one crawl.
pub async fn run(fetcher: &Fetcher, request: &CrawlRequest) -> CrawlResult {
    let started = Instant::now();
    let mut output = CrawlOutput {
        crawled: 0,
        links: None,
        pages: Vec::new(),
        response_time_ms: 0,
        total_found: 0,
        urls: None,
        sitemap_found: None,
    };

    let Some(seed_origin) = origin_of(&request.url) else {
        output.response_time_ms = started.elapsed().as_millis() as u64;
        return CrawlResult {
            output,
            notice: Some(format!("not a crawlable URL: {}", request.url)),
        };
    };

    let robots = if request.respect_robots {
        fetch_robots(fetcher, &seed_origin, request.force_refresh).await
    } else {
        Robots::default()
    };

    let mut visited: HashSet<String> = HashSet::new();
    let mut queued: HashSet<String> = HashSet::new();
    let mut frontier: VecDeque<(String, usize)> = VecDeque::new();
    let mut links: Vec<CrawlLink> = Vec::new();
    let mut map_urls: Vec<String> = vec![canonical_for_output(&request.url)];

    let seed = canonical_for_crawl(&request.url);
    queued.insert(seed);
    frontier.push_back((strip_fragment(&request.url), 0));

    // Sitemaps are a seed source, not a traversal order. `sitemap` and `map` require them;
    // `auto` uses them when they answer and falls back to link traversal when they do not.
    let wants_sitemaps = matches!(
        request.strategy,
        Strategy::Sitemap | Strategy::Map | Strategy::Auto
    );
    if wants_sitemaps {
        let (sitemap_urls, found) =
            discover_sitemap_urls(fetcher, &seed_origin, &robots, request).await;
        if request.strategy != Strategy::Auto {
            output.sitemap_found = Some(found);
        }
        for url in sitemap_urls {
            let key = canonical_for_crawl(&url);
            if queued.insert(key) {
                if request.strategy == Strategy::Map {
                    map_urls.push(canonical_for_output(&url));
                }
                frontier.push_back((url, 0));
            }
        }
    }

    // The gate is per origin and shared by the wave. A crawl is same-origin by construction, so
    // one gate is the whole politeness policy.
    let robot_delay = robots
        .crawl_delay()
        .map(Duration::from_secs_f64)
        .filter(|d| !d.is_zero())
        .unwrap_or_default();
    let delay = fetcher.crawl_delay().max(robot_delay);
    let gate = Arc::new(tokio::sync::Mutex::new(
        Instant::now()
            .checked_sub(delay)
            .unwrap_or_else(Instant::now),
    ));
    let concurrency = fetcher.crawl_concurrency().max(1);
    let mut started_pages = 0usize;

    while !frontier.is_empty() && started_pages < request.max_pages {
        let mut wave: Vec<(String, usize)> = Vec::new();
        while wave.len() < concurrency && started_pages + wave.len() < request.max_pages {
            let Some((url, depth)) = pop(&mut frontier, request.strategy) else {
                break;
            };
            let key = canonical_for_crawl(&url);
            if !visited.insert(key) {
                continue;
            }
            // Politeness before the request, not after: a refused path is a request not made.
            if url::Url::parse(&url).is_ok_and(|parsed| !robots.is_allowed(parsed.path())) {
                tracing::debug!(url, "robots.txt disallows this path");
                continue;
            }
            wave.push((url, depth));
        }
        if wave.is_empty() {
            break;
        }
        started_pages += wave.len();

        let outcomes = futures_util::future::join_all(wave.iter().map(|(url, _)| {
            let gate = Arc::clone(&gate);
            async move {
                // Revalidate when this build has a validator for the URL and the caller did not
                // ask for a forced re-read. A 304 is cheaper than a page and is the whole point of
                // keeping the `crawl_etags` table.
                let conditional = if request.force_refresh {
                    None
                } else {
                    fetcher
                        .store()
                        .and_then(|store| store.get_crawl_etag(url).ok().flatten())
                        .filter(|row| !row.is_empty())
                        .map(|row| crate::Conditional {
                            etag: row.etag,
                            last_modified: row.last_modified,
                        })
                };
                wait_turn(&gate, delay).await;
                fetcher
                    .fetch_with_conditional(
                        url,
                        &FetchRequest {
                            render: false,
                            force_refresh: request.force_refresh,
                            headers: Vec::new(),

                            ..FetchRequest::default()
                        },
                        conditional.as_ref(),
                    )
                    .await
            }
        }))
        .await;

        for ((url, depth), outcome) in wave.into_iter().zip(outcomes) {
            let payload = if outcome.not_modified {
                // The origin confirmed the stored copy. Use it, and refresh the validator row
                // only when the 304 carried one (a 304 may repeat the ETag or send nothing).
                if let Some(store) = fetcher.store()
                    && (outcome.etag.is_some() || outcome.last_modified.is_some())
                {
                    let _ = store.put_crawl_etag(
                        &url,
                        &seed_origin,
                        outcome.etag.as_deref(),
                        outcome.last_modified.as_deref(),
                    );
                }
                match revalidated_copy(fetcher, &url).await {
                    Some(payload) => payload,
                    None => {
                        tracing::debug!(url, "304 without a stored copy; the page is skipped");
                        continue;
                    }
                }
            } else if outcome.failure.is_some() {
                tracing::debug!(url, "page could not be read; the crawl continues");
                continue;
            } else {
                if let Some(store) = fetcher.store()
                    && (outcome.etag.is_some() || outcome.last_modified.is_some())
                {
                    let _ = store.put_crawl_etag(
                        &url,
                        &seed_origin,
                        outcome.etag.as_deref(),
                        outcome.last_modified.as_deref(),
                    );
                }
                outcome.payload
            };
            output.crawled += 1;
            let page_url = canonical_for_output(&payload.url);

            if request.strategy != Strategy::Map {
                output.pages.push(CrawlPage {
                    url: page_url.clone(),
                    title: payload.title.clone(),
                    markdown: payload.markdown.clone(),
                    depth: depth as i64,
                    // The evidence builder is `m5`'s; a crawl page is not a query result, so
                    // there is no query to cite against here.
                    evidence: None,
                    content_completeness: payload.content_completeness.as_ref().map(|c| {
                        ferret_core::crawl::ContentCompleteness {
                            level: c.level,
                            reason: c.reason,
                            settled_by: c.settled_by,
                        }
                    }),
                });
            }

            if depth >= request.max_depth {
                continue;
            }
            for target in payload.links.iter() {
                let absolute = match url::Url::parse(&url)
                    .ok()
                    .and_then(|base| base.join(target).ok())
                {
                    Some(u) => u.to_string(),
                    None => continue,
                };
                if request.extract_links {
                    links.push(CrawlLink {
                        from: page_url.clone(),
                        to: canonical_for_output(&absolute),
                    });
                }
                if origin_of(&absolute).as_deref() != Some(seed_origin.as_str()) {
                    continue;
                }
                if !matches_patterns(
                    &absolute,
                    &request.include_patterns,
                    &request.exclude_patterns,
                ) {
                    continue;
                }
                let key = canonical_for_crawl(&absolute);
                if visited.contains(&key) || !queued.insert(key) {
                    continue;
                }
                if request.strategy == Strategy::Map {
                    map_urls.push(canonical_for_output(&absolute));
                }
                frontier.push_back((strip_fragment(&absolute), depth + 1));
            }
        }
    }

    output.total_found = queued.len() as i64;
    if request.strategy == Strategy::Map {
        output.urls = Some(map_urls);
    }
    if request.extract_links {
        output.links = Some(links);
    }
    output.response_time_ms = started.elapsed().as_millis() as u64;
    CrawlResult {
        output,
        notice: None,
    }
}

/// The stored page a `304` just revalidated, or a real read when the copy is gone.
///
/// A validator can outlive the row it described — a cleared cache, a different data directory —
/// and a 304 with nothing to reuse is not an answer. In that case the page is read unconditionally
/// once; asking again with the same validator would only get the same 304.
async fn revalidated_copy(fetcher: &Fetcher, url: &str) -> Option<ferret_core::FetchOutput> {
    if let Some(row) = fetcher
        .store()
        .and_then(|store| store.get_content(url).ok().flatten())
    {
        return Some(crate::cached_outcome(row, Instant::now()).payload);
    }
    let fresh = fetcher
        .fetch(
            url,
            &FetchRequest {
                render: false,
                force_refresh: true,
                headers: Vec::new(),

                ..FetchRequest::default()
            },
        )
        .await;
    fresh.failure.is_none().then_some(fresh.payload)
}

/// Wait until this request may start, and claim the slot.
///
/// The mutex is held across the sleep on purpose: holding it is what serialises starts. It is
/// released before the request itself, so two responses still overlap.
async fn wait_turn(gate: &tokio::sync::Mutex<Instant>, delay: Duration) {
    let mut last = gate.lock().await;
    let elapsed = last.elapsed();
    if elapsed < delay {
        tokio::time::sleep(delay - elapsed).await;
    }
    *last = Instant::now();
}

fn pop(frontier: &mut VecDeque<(String, usize)>, strategy: Strategy) -> Option<(String, usize)> {
    match strategy {
        Strategy::Dfs => frontier.pop_back(),
        _ => frontier.pop_front(),
    }
}

async fn fetch_robots(fetcher: &Fetcher, origin: &str, force_refresh: bool) -> Robots {
    let url = format!("{origin}/robots.txt");
    let outcome = fetcher
        .fetch(
            &url,
            &FetchRequest {
                render: false,
                force_refresh,
                headers: Vec::new(),

                ..FetchRequest::default()
            },
        )
        .await;
    match (outcome.failure, outcome.raw_html) {
        // A missing robots.txt allows everything; a found one is parsed from the top.
        (None, Some(html)) => Robots::parse(&html),
        _ => Robots::default(),
    }
}

/// Discover sitemap URLs, one index level deep, within a deadline.
///
/// Returns the seed-origin URLs that passed the scope and pattern filters, freshest first, plus
/// whether any sitemap document actually answered. An error is an empty answer: sitemap discovery
/// is best-effort, and a crawl that can proceed without one should.
async fn discover_sitemap_urls(
    fetcher: &Fetcher,
    origin: &str,
    robots: &Robots,
    request: &CrawlRequest,
) -> (Vec<String>, bool) {
    let deadline = Instant::now() + SITEMAP_DEADLINE;
    let mut queue: VecDeque<String> = sitemap::candidates(robots.sitemaps(), origin)
        .into_iter()
        .collect();
    let mut seen_docs: HashSet<String> = HashSet::new();
    let mut docs = 0usize;
    let mut found = false;
    let mut entries: Vec<sitemap::SitemapEntry> = Vec::new();

    while let Some(doc_url) = queue.pop_front() {
        if Instant::now() >= deadline || docs >= MAX_SITEMAPS || entries.len() >= MAX_SITEMAP_URLS {
            break;
        }
        if !(doc_url.starts_with("http://") || doc_url.starts_with("https://")) {
            continue;
        }
        if !seen_docs.insert(strip_fragment(&doc_url)) {
            continue;
        }
        docs += 1;
        let outcome = fetcher
            .fetch(
                &doc_url,
                &FetchRequest {
                    render: false,
                    force_refresh: request.force_refresh,
                    headers: Vec::new(),

                    ..FetchRequest::default()
                },
            )
            .await;
        if outcome.failure.is_some() {
            tracing::debug!(url = %doc_url, "sitemap could not be read");
            continue;
        }
        let body = outcome
            .raw_html
            .unwrap_or_else(|| outcome.payload.markdown.clone());
        match sitemap::parse(&body) {
            SitemapDoc::Urls(mut list) => {
                found = true;
                entries.append(&mut list);
            }
            SitemapDoc::Index(children) => {
                found = true;
                for child in children {
                    if queue.len() < MAX_SITEMAPS {
                        queue.push_back(child);
                    }
                }
            }
            SitemapDoc::Empty => {}
        }
    }

    // Freshest first, so a page budget keeps the pages the site last touched.
    sitemap::sort_entries(&mut entries);
    let mut urls: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for entry in entries {
        let url = strip_fragment(&entry.url);
        if origin_of(&url).as_deref() != Some(origin) {
            continue;
        }
        if !matches_patterns(&url, &request.include_patterns, &request.exclude_patterns) {
            continue;
        }
        if seen.insert(canonical_for_crawl(&url)) {
            urls.push(url);
        }
        if urls.len() >= MAX_SITEMAP_URLS {
            break;
        }
    }
    (urls, found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragments_are_not_page_identity() {
        assert_eq!(
            strip_fragment("https://x.com/docs#install"),
            "https://x.com/docs"
        );
        assert_eq!(
            canonical_for_crawl("https://x.com/docs/#a"),
            "https://x.com/docs"
        );
    }

    #[test]
    fn the_two_canonical_forms_differ_where_it_matters() {
        assert_eq!(canonical_for_crawl("https://x.com/"), "https://x.com/");
        assert_eq!(canonical_for_output("https://x.com/"), "https://x.com");
        assert_eq!(canonical_for_output("https://x.com"), "https://x.com");
        assert_eq!(canonical_for_output("https://x.com/a/"), "https://x.com/a");
        assert_eq!(
            canonical_for_output("https://x.com/a?b=1"),
            "https://x.com/a?b=1"
        );
    }

    #[test]
    fn the_origin_includes_the_port() {
        assert_eq!(
            origin_of("https://x.com:8443/a/b").as_deref(),
            Some("https://x.com:8443")
        );
        assert_eq!(
            origin_of("https://x.com/a").as_deref(),
            Some("https://x.com")
        );
        assert_eq!(origin_of("not a url"), None);
    }

    #[test]
    fn include_and_exclude_patterns_are_regexes() {
        let include = vec!["/docs/".to_string()];
        let exclude = vec!["/docs/private".to_string()];
        assert!(matches_patterns("https://x.com/docs/a", &include, &exclude));
        assert!(!matches_patterns(
            "https://x.com/docs/private/1",
            &include,
            &exclude
        ));
        assert!(!matches_patterns(
            "https://x.com/blog/a",
            &include,
            &exclude
        ));
    }

    /// A typo in an exclude pattern must not empty the crawl.
    #[test]
    fn an_unparseable_pattern_excludes_nothing() {
        let exclude = vec!["[unclosed".to_string()];
        assert!(matches_patterns("https://x.com/a", &[], &exclude));
    }

    #[test]
    fn a_strategy_name_round_trips() {
        for raw in ["bfs", "BFS", "dfs", "sitemap", "map", "auto"] {
            let parsed = Strategy::parse(raw).expect("known");
            assert_eq!(Strategy::parse(parsed.as_str()), Some(parsed));
        }
        assert_eq!(Strategy::parse("bogus"), None);
    }
}
