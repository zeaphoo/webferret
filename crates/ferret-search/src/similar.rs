//! `find-similar`: pages that resemble a page, or a concept.
//!
//! Two retrievers answer — full-text over the local store, and an ordinary web search — and their
//! ranked lists are fused by reciprocal rank. `docs/spec/find-similar.md` is the written form of the
//! behaviour; this file follows it.
//!
//! The concept implies a third retriever this build does not have: an embedding index. Absence is
//! **stated in the payload** (`embedding_available: false` plus a `cold_start` advisory) rather than
//! left for a caller to infer from disappointing results. A keyword answer read as a semantic one
//! is worse than a keyword answer labelled as such.
//!
//! Two details are easy to get wrong and are pinned by tests:
//!
//! 1. **`relevance_score` is the raw fused score** — a top hit is `1/61`, not `1.0`. A weak set
//!    normalised to 1.0 would read as a strong match.
//! 2. **The legs are fused with `k = 60`**, so a page both legs return outranks a page only one
//!    returns, which is the point of running both.

use std::collections::HashMap;
use std::time::Instant;

use ferret_core::types::find_similar::{FindSimilarOutput, MatchSignals, SimilarResult};
use ferret_store::Store;

use crate::key_terms::{concept_terms, extract_key_terms, fts_query};

/// Reciprocal-rank constant, the same as everywhere else in this project.
const RRF_K: f64 = 60.0;
/// Below this, the best fused score is reported as a weak match.
const WEAK_TOP_SCORE: f64 = 0.02;
/// A cache leg this small is thin evidence for a concept query.
const THIN_CACHE_HITS: i64 = 3;

/// What a caller asked for.
#[derive(Debug, Clone)]
pub struct SimilarRequest {
    /// A page to find neighbours of.
    pub url: Option<String>,
    /// Or a concept to search for.
    pub concept: Option<String>,
    pub max_results: usize,
    pub include_cache: bool,
    pub include_web: bool,
    pub include_domains: Vec<String>,
    pub exclude_domains: Vec<String>,
}

impl SimilarRequest {
    pub fn concept(concept: impl Into<String>) -> Self {
        Self {
            url: None,
            concept: Some(concept.into()),
            max_results: 10,
            include_cache: true,
            include_web: true,
            include_domains: Vec::new(),
            exclude_domains: Vec::new(),
        }
    }

    fn concept_text(&self) -> Option<&str> {
        self.concept
            .as_deref()
            .filter(|concept| !concept.trim().is_empty())
    }
}

/// The page a `url` seed names, once it has been read out of the store.
///
/// One owned struct rather than a borrowed view of a tuple: the borrowed view existed only because
/// the row was read in a closure, and it put a lifetime on every signature downstream.
struct Seed {
    url: String,
    title: String,
    markdown: String,
}

/// One candidate from a leg, before fusion.
#[derive(Debug, Clone)]
pub struct LegHit {
    pub url: String,
    pub title: String,
}

/// Which leg a candidate came from. Fusion order and the reported `source` both follow the legs.
#[derive(Clone, Copy)]
enum Leg {
    Cache,
    Web,
}

impl Leg {
    const ALL: [Leg; 2] = [Leg::Cache, Leg::Web];

    fn source(self) -> &'static str {
        match self {
            Leg::Cache => "cache",
            Leg::Web => "search",
        }
    }

    /// Only the cache leg has a full-text rank to report. 1-based.
    fn fts5_rank(self, rank: usize) -> Option<i64> {
        match self {
            Leg::Cache => Some(rank as i64 + 1),
            Leg::Web => None,
        }
    }
}

/// Which leg a response reports as having answered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Method {
    Hybrid,
    Search,
    Fts5,
}

impl Method {
    fn of(cache_hits: i64, search_hits: i64) -> Method {
        match (cache_hits > 0, search_hits > 0) {
            (true, true) => Method::Hybrid,
            (_, true) => Method::Search,
            // The name is the strongest leg that answered, not the fact that nothing did: without
            // an embedding index the answer is full-text, and it says so.
            _ => Method::Fts5,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Method::Hybrid => "hybrid",
            Method::Search => "search",
            Method::Fts5 => "fts5",
        }
    }
}

/// Fuse the legs by reciprocal rank.
///
/// One pass over both legs: a page is created the first time it is seen and its score accumulates
/// every time it is seen again. The sort is stable and the cache leg is walked first, so a tie
/// keeps the cache result ahead.
pub fn fuse(cache: &[LegHit], web: &[LegHit]) -> Vec<SimilarResult> {
    let mut results: Vec<SimilarResult> = Vec::new();
    let mut scores: Vec<f64> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();

    for (leg, hits) in Leg::ALL.into_iter().zip([cache, web]) {
        for (rank, hit) in hits.iter().enumerate() {
            let contribution = 1.0 / (RRF_K + rank as f64 + 1.0);
            match positions.get(&hit.url) {
                Some(&at) => scores[at] += contribution,
                None => {
                    positions.insert(hit.url.clone(), results.len());
                    scores.push(contribution);
                    results.push(SimilarResult {
                        url: hit.url.clone(),
                        title: hit.title.clone(),
                        // The evidence a caller needs is the score, not five page bodies.
                        markdown: String::new(),
                        relevance_score: 0.0,
                        source: leg.source().to_string(),
                        match_signals: MatchSignals {
                            fts5_rank: leg.fts5_rank(rank),
                            fused_score: 0.0,
                        },
                    });
                }
            }
        }
    }

    for (result, score) in results.iter_mut().zip(&scores) {
        result.match_signals.fused_score = *score;
        // The raw fused score, deliberately not normalised.
        result.relevance_score = *score;
    }
    results.sort_by(|a, b| {
        b.relevance_score
            .partial_cmp(&a.relevance_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    results
}

/// Keep only results inside the domain filters, when any were given.
pub fn filter_domains(results: Vec<SimilarResult>, request: &SimilarRequest) -> Vec<SimilarResult> {
    results
        .into_iter()
        .filter(|result| {
            let host = host_of(&result.url);
            let listed = |entries: &[String]| {
                entries
                    .iter()
                    .any(|entry| host_matches(host.as_deref(), entry))
            };
            if !request.include_domains.is_empty() && !listed(&request.include_domains) {
                return false;
            }
            // An exclude wins over an include.
            !listed(&request.exclude_domains)
        })
        .collect()
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_string))
}

/// A host matches an entry when it is the entry, or is a subdomain of it.
fn host_matches(host: Option<&str>, entry: &str) -> bool {
    let Some(host) = host else { return false };
    let entry = entry.trim().trim_start_matches('.');
    host.eq_ignore_ascii_case(entry)
        || (host.len() > entry.len()
            && host.is_char_boundary(host.len() - entry.len())
            && host
                .to_ascii_lowercase()
                .ends_with(&format!(".{}", entry.to_ascii_lowercase())))
}

/// The `cold_start` advisory: what the answer does not rest on.
///
/// Three notices, always in this order, and the second one counts **cache hits** rather than
/// returned results: results are limited and filtered after fusion, so a `limit=2` request over five
/// cache hits must not report "Only 2 cache matches".
fn cold_start(cache_hits: i64, cache_size: i64, weak: bool) -> String {
    const NO_EMBEDDINGS: &str = "Embeddings unavailable or index empty (cached pages have not been \
                                 embedded yet). Falling back to FTS5 keyword ranking.";
    const WEAK: &str = "The top result is a weak match; per-result relevance_score is the raw fused \
                        score so callers see actual signal strength.";

    let mut notes: Vec<String> = vec![NO_EMBEDDINGS.to_string()];
    if cache_hits > 0 && cache_hits < THIN_CACHE_HITS {
        notes.push(format!(
            "Only {cache_hits} cache matches for this concept query (cache has {cache_size} \
             pages overall). Enable include_web=true or crawl relevant sources to corroborate."
        ));
    }
    if weak {
        notes.push(WEAK.to_string());
    }
    notes.join(" ")
}

/// What each leg contributed, and what the cache held.
struct Census {
    cache_hits: i64,
    search_hits: i64,
    cache_size: i64,
    seeded: bool,
}

/// Assemble the payload.
fn output(results: Vec<SimilarResult>, census: &Census, total_time_ms: u64) -> FindSimilarOutput {
    // No results is not a weak match: there is nothing to call weak, and the advisory already says
    // the index is empty. Capture `f04` is the case — an empty answer carries only the first notice.
    let weak = results
        .first()
        .is_some_and(|result| result.relevance_score < WEAK_TOP_SCORE);
    FindSimilarOutput {
        cold_start: cold_start(census.cache_hits, census.cache_size, weak),
        results,
        method: Method::of(census.cache_hits, census.search_hits)
            .as_str()
            .to_string(),
        cache_hits: census.cache_hits,
        search_hits: census.search_hits,
        embedding_available: false,
        cache_seeded: census.seeded.then_some(true),
        total_time_ms,
        response_time_ms: total_time_ms,
        evidence: None,
    }
}

/// Read the seed page out of the store, if the URL names a page this install already has.
fn seed_from_cache(store: Option<&Store>, url: Option<&str>) -> Option<Seed> {
    let store = store?;
    let row = store.get_content(url?).ok().flatten()?;
    Some(Seed {
        url: row.url,
        title: row.title.unwrap_or_default(),
        markdown: row.markdown.unwrap_or_default(),
    })
}

/// The terms the cache leg searches for.
fn key_terms(request: &SimilarRequest, seed: Option<&Seed>) -> Vec<String> {
    match (request.concept_text(), seed) {
        (Some(concept), _) => concept_terms(concept),
        (None, Some(seed)) => extract_key_terms(&seed.markdown, &seed.title),
        (None, None) => Vec::new(),
    }
}

fn is_seed(seed: Option<&Seed>, url: &str) -> bool {
    seed.is_some_and(|seed| seed.url == url)
}

/// The cache leg: a full-text query over the store, with the seed excluded.
fn cache_leg(
    store: Option<&Store>,
    expression: &str,
    request: &SimilarRequest,
    seed: Option<&Seed>,
) -> (Vec<LegHit>, i64) {
    let Some(store) = store.filter(|_| request.include_cache && !expression.is_empty()) else {
        return (Vec::new(), 0);
    };
    let cache_size = store.stats().map(|stats| stats.pages).unwrap_or(0);
    let Ok(rows) = store.query_content(expression, request.max_results * 2) else {
        return (Vec::new(), cache_size);
    };
    let hits = rows
        .into_iter()
        .filter(|row| !is_seed(seed, &row.url))
        .map(|row| LegHit {
            url: row.url,
            title: row.title.unwrap_or_default(),
        })
        .collect();
    (hits, cache_size)
}

/// The web leg: an ordinary search, asked the concept or the seed page's title.
async fn web_leg(
    service: &crate::SearchService,
    request: &SimilarRequest,
    seed: Option<&Seed>,
) -> Vec<LegHit> {
    if !request.include_web {
        return Vec::new();
    }
    let query = match request.concept_text() {
        Some(concept) => concept.to_string(),
        None => seed.map(|seed| seed.title.clone()).unwrap_or_default(),
    };
    if query.trim().is_empty() {
        return Vec::new();
    }
    let mut search = crate::SearchRequest::new(query);
    search.max_results = request.max_results;
    service
        .search(search)
        .await
        .results
        .into_iter()
        .filter(|item| !is_seed(seed, &item.url))
        .map(|item| LegHit {
            url: item.url,
            title: item.title,
        })
        .collect()
}

/// Run a `find-similar` request over the two legs this build has.
pub async fn run(
    request: &SimilarRequest,
    service: &crate::SearchService,
    store: Option<&Store>,
) -> FindSimilarOutput {
    let started = Instant::now();

    // A URL seed contributes its own text to the key terms when it is cached. The seed itself is
    // excluded from both legs: a page is not similar to itself.
    let seed = seed_from_cache(store, request.url.as_deref());
    let expression = fts_query(&key_terms(request, seed.as_ref()));

    let (cache, cache_size) = cache_leg(store, &expression, request, seed.as_ref());
    let web = web_leg(service, request, seed.as_ref()).await;

    let census = Census {
        cache_hits: cache.len() as i64,
        search_hits: web.len() as i64,
        cache_size,
        seeded: seed.is_some(),
    };
    let results: Vec<SimilarResult> = filter_domains(fuse(&cache, &web), request)
        .into_iter()
        .take(request.max_results)
        .collect();

    output(results, &census, started.elapsed().as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(url: &str) -> LegHit {
        LegHit {
            url: url.to_string(),
            title: url.to_string(),
        }
    }

    fn census(cache_hits: i64, search_hits: i64) -> Census {
        Census {
            cache_hits,
            search_hits,
            cache_size: 51,
            seeded: false,
        }
    }

    #[test]
    fn a_page_found_by_both_legs_outranks_one_found_by_either() {
        let fused = fuse(
            &[hit("https://a.example/")],
            &[hit("https://b.example/"), hit("https://a.example/")],
        );
        assert_eq!(fused[0].url, "https://a.example/");
        assert!(fused[0].match_signals.fused_score > fused[1].match_signals.fused_score);
        assert_eq!(fused[0].source, "cache", "the first leg that returned it");
    }

    /// The scores are raw RRF contributions, not normalised: a top hit is 1/61.
    #[test]
    fn the_score_is_the_raw_fused_signal() {
        let fused = fuse(&[hit("https://a.example/")], &[]);
        assert!((fused[0].relevance_score - 1.0 / 61.0).abs() < 1e-12);
        assert_eq!(fused[0].match_signals.fts5_rank, Some(1));
    }

    #[test]
    fn ranks_continue_down_each_leg() {
        let fused = fuse(&[hit("https://a.example/"), hit("https://b.example/")], &[]);
        let ranks: Vec<Option<i64>> = fused.iter().map(|r| r.match_signals.fts5_rank).collect();
        assert_eq!(ranks, vec![Some(1), Some(2)]);
    }

    #[test]
    fn a_search_only_result_has_no_fts5_rank() {
        let fused = fuse(&[], &[hit("https://a.example/")]);
        assert_eq!(fused[0].source, "search");
        assert!(fused[0].match_signals.fts5_rank.is_none());
    }

    #[test]
    fn markdown_is_stripped_by_default() {
        let fused = fuse(&[hit("https://a.example/")], &[]);
        assert_eq!(fused[0].markdown, "");
    }

    #[test]
    fn domain_filters_apply_to_both_sides() {
        let results = fuse(
            &[hit("https://keep.example/a"), hit("https://drop.example/b")],
            &[],
        );
        let mut request = SimilarRequest::concept("q");
        request.include_domains = vec!["keep.example".to_string()];
        let filtered = filter_domains(results, &request);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].url, "https://keep.example/a");
    }

    #[test]
    fn a_filter_matches_subdomains_and_not_siblings() {
        let results = fuse(
            &[
                hit("https://docs.keep.example/a"),
                hit("https://notkeep.example/b"),
            ],
            &[],
        );
        let mut request = SimilarRequest::concept("q");
        request.include_domains = vec!["keep.example".to_string()];
        let kept: Vec<String> = filter_domains(results, &request)
            .into_iter()
            .map(|result| result.url)
            .collect();
        assert_eq!(kept, vec!["https://docs.keep.example/a".to_string()]);
    }

    #[test]
    fn an_exclude_filter_wins() {
        let results = fuse(&[hit("https://drop.example/b")], &[]);
        let mut request = SimilarRequest::concept("q");
        request.exclude_domains = vec!["drop.example".to_string()];
        assert!(filter_domains(results, &request).is_empty());

        // Listed by both: still gone.
        let results = fuse(&[hit("https://drop.example/b")], &[]);
        let mut request = SimilarRequest::concept("q");
        request.include_domains = vec!["drop.example".to_string()];
        request.exclude_domains = vec!["drop.example".to_string()];
        assert!(filter_domains(results, &request).is_empty());
    }

    #[test]
    fn the_method_names_its_strongest_leg() {
        assert_eq!(Method::of(3, 0).as_str(), "fts5");
        assert_eq!(Method::of(0, 3).as_str(), "search");
        assert_eq!(Method::of(3, 3).as_str(), "hybrid");
        assert_eq!(Method::of(0, 0).as_str(), "fts5");
    }

    #[test]
    fn a_thin_cache_says_so() {
        let notice = cold_start(2, 51, false);
        assert!(notice.contains("Only 2 cache matches"));
        assert!(notice.contains("51 pages"));
        assert!(
            notice.starts_with("Embeddings unavailable"),
            "the first cause is named first"
        );
    }

    #[test]
    fn a_weak_top_match_says_so() {
        assert!(cold_start(3, 51, true).contains("weak match"));
        assert!(!cold_start(3, 51, false).contains("weak match"));
    }

    #[test]
    fn the_thin_cache_notice_counts_cache_hits_not_results() {
        // Two cache hits, and a limit that would have returned only one of them.
        let results = fuse(&[hit("https://a.example/")], &[]);
        let payload = output(results, &census(2, 0), 5);
        assert!(
            payload.cold_start.contains("Only 2 cache matches"),
            "{}",
            payload.cold_start
        );
        assert_eq!(payload.results.len(), 1);
    }

    #[test]
    fn no_hits_still_answers_with_the_first_notice_only() {
        let payload = output(Vec::new(), &census(0, 0), 5);
        assert_eq!(
            payload.cold_start,
            "Embeddings unavailable or index empty (cached pages have not been embedded yet). \
             Falling back to FTS5 keyword ranking."
        );
        assert!(!payload.embedding_available);
        assert_eq!(payload.cache_seeded, None);
    }

    #[test]
    fn a_cached_seed_is_reported() {
        let seeded = Census {
            seeded: true,
            ..census(3, 0)
        };
        assert_eq!(output(Vec::new(), &seeded, 5).cache_seeded, Some(true));
    }
}
