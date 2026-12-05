//! The `crawl` tool: a bounded, polite traversal of one origin.
//!
//! What is here: BFS and DFS over a same-origin frontier, depth and page bounds, include
//! and exclude patterns, canonical dedup, `robots.txt` with crawl delays, and link edges.
//!
//! What is not, and says so: sitemaps (`strategy: sitemap|map|auto`), conditional
//! requests, per-page evidence, and token budgets. Those are recorded in the change rather
//! than approximated, because a half-built sitemap crawler answers with fewer pages and no
//! indication that it did.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use ferret_core::types::crawl::{CrawlLink, CrawlOutput, CrawlPage};

use crate::robots::Robots;
use crate::{FetchRequest, Fetcher};

/// How a frontier is consumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Strategy {
    /// Frontier popped from the front: breadth first.
    #[default]
    Bfs,
    /// Frontier popped from the back: depth first.
    Dfs,
    /// Recognised, not implemented.
    Sitemap,
    Map,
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

    /// The notice an unimplemented strategy returns, or `None` when it runs.
    pub fn unimplemented(self) -> Option<&'static str> {
        match self {
            Self::Bfs | Self::Dfs => None,
            Self::Sitemap => Some(
                "strategy=sitemap is not implemented in this build; it needs sitemap \
                 discovery and parsing. Use strategy=bfs or strategy=dfs.",
            ),
            Self::Map => Some(
                "strategy=map is not implemented in this build; the URL-only map answer is \
                 its own surface. Use strategy=bfs or strategy=dfs.",
            ),
            Self::Auto => Some(
                "strategy=auto is not implemented in this build; it depends on sitemap \
                 probing. Use strategy=bfs or strategy=dfs.",
            ),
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
    };

    if let Some(notice) = request.strategy.unimplemented() {
        output.response_time_ms = started.elapsed().as_millis() as u64;
        return CrawlResult {
            output,
            notice: Some(notice.to_string()),
        };
    }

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
    let min_interval = robots
        .crawl_delay()
        .map(Duration::from_secs_f64)
        .filter(|d| !d.is_zero());

    let mut visited: HashSet<String> = HashSet::new();
    let mut queued: HashSet<String> = HashSet::new();
    let mut frontier: VecDeque<(String, usize)> = VecDeque::new();
    let mut links: Vec<CrawlLink> = Vec::new();
    let mut last_fetch: Option<Instant> = None;

    let seed = canonical_for_crawl(&request.url);
    queued.insert(seed.clone());
    frontier.push_back((strip_fragment(&request.url), 0));

    while let Some((url, depth)) = pop(&mut frontier, request.strategy) {
        if output.pages.len() >= request.max_pages {
            break;
        }
        let key = canonical_for_crawl(&url);
        if !visited.insert(key) {
            continue;
        }

        // Politeness before the request, not after: a refused path is a request not made.
        if url::Url::parse(&url).is_ok_and(|parsed| !robots.is_allowed(parsed.path())) {
            tracing::debug!(url, "robots.txt disallows this path");
            continue;
        }
        if let (Some(interval), Some(last)) = (min_interval, last_fetch) {
            let elapsed = last.elapsed();
            if elapsed < interval {
                tokio::time::sleep(interval - elapsed).await;
            }
        }

        let outcome = fetcher
            .fetch(
                &url,
                &FetchRequest {
                    render: false,
                    force_refresh: request.force_refresh,
                    headers: Vec::new(),
                },
            )
            .await;
        last_fetch = Some(Instant::now());
        if outcome.failure.is_some() {
            tracing::debug!(url, "page could not be read; the crawl continues");
            continue;
        }

        output.crawled += 1;
        output.pages.push(CrawlPage {
            url: canonical_for_output(&outcome.payload.url),
            title: outcome.payload.title.clone(),
            markdown: outcome.payload.markdown.clone(),
            depth: depth as i64,
            // Not built yet — see the change's D5. The reference cites the sentences a
            // query would match, which needs the evidence builder `m5` brings.
            evidence: None,
            // The same three-field object, rebuilt because each tool's payload module owns
            // its own copy of the type rather than sharing one across tools.
            content_completeness: outcome.payload.content_completeness.as_ref().map(|c| {
                ferret_core::crawl::ContentCompleteness {
                    level: c.level,
                    reason: c.reason,
                    settled_by: c.settled_by,
                }
            }),
        });

        if depth >= request.max_depth {
            continue;
        }
        for target in outcome.payload.links.iter() {
            let absolute = match url::Url::parse(&url)
                .ok()
                .and_then(|base| base.join(target).ok())
            {
                Some(u) => u.to_string(),
                None => continue,
            };
            if origin_of(&absolute).as_deref() != Some(seed_origin.as_str()) {
                if request.extract_links {
                    links.push(CrawlLink {
                        from: canonical_for_output(&url),
                        to: canonical_for_output(&absolute),
                    });
                }
                continue;
            }
            if request.extract_links {
                links.push(CrawlLink {
                    from: canonical_for_output(&url),
                    to: canonical_for_output(&absolute),
                });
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
            frontier.push_back((strip_fragment(&absolute), depth + 1));
        }
    }

    output.total_found = queued.len() as i64;
    if request.extract_links {
        output.links = Some(links);
    }
    output.response_time_ms = started.elapsed().as_millis() as u64;
    CrawlResult {
        output,
        notice: None,
    }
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
            },
        )
        .await;
    match (outcome.failure, outcome.raw_html) {
        // A missing robots.txt allows everything; a found one is parsed from the top.
        (None, Some(html)) => Robots::parse(&html),
        _ => Robots::default(),
    }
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
        // The visited set keeps the root slash; the emitted URL drops it.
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
    fn the_strategies_the_port_lacks_name_themselves() {
        for strategy in [Strategy::Sitemap, Strategy::Map, Strategy::Auto] {
            let notice = strategy
                .unimplemented()
                .expect("unimplemented names itself");
            assert!(notice.contains(strategy.as_str()), "{notice}");
            assert!(notice.contains("strategy=bfs"), "it names what works");
        }
        assert!(Strategy::Bfs.unimplemented().is_none());
        assert!(Strategy::Dfs.unimplemented().is_none());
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
