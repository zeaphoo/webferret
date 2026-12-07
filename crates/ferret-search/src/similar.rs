//! `find-similar`: pages that resemble a page, or a concept.
//!
//! Three retrievers can answer — full-text over the local store, an ordinary web search, and a
//! vector leg over the local embedding table — and their ranked lists are fused by reciprocal rank.
//! `docs/spec/find-similar.md` is the written form of the behaviour; this file follows it.
//!
//! The vector leg exists only when an embedding service is configured **and** the table has vectors
//! for it. Absence is stated in the payload (`embedding_available: false` plus a `cold_start`
//! advisory) rather than left for a caller to infer from disappointing results. A keyword answer
//! read as a semantic one is worse than a keyword answer labelled as such.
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
use ferret_core::vector::cosine;
use ferret_embed::EmbeddingClient;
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
    Vector,
}

impl Leg {
    const ALL: [Leg; 3] = [Leg::Cache, Leg::Web, Leg::Vector];

    fn source(self) -> &'static str {
        match self {
            Leg::Cache => "cache",
            Leg::Web => "search",
            Leg::Vector => "vector",
        }
    }

    /// Only the cache leg has a full-text rank to report. 1-based.
    fn fts5_rank(self, rank: usize) -> Option<i64> {
        match self {
            Leg::Cache => Some(rank as i64 + 1),
            Leg::Web | Leg::Vector => None,
        }
    }
}

/// Which leg a response reports as having answered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Method {
    Hybrid,
    Search,
    Vector,
    Fts5,
}

impl Method {
    /// More than one leg answered means `hybrid`; one means its own name.
    ///
    /// The empty answer is named `fts5` because that is the leg a keyword install always has — the
    /// name says what was tried, not what was found.
    fn of(cache_hits: i64, search_hits: i64, vector_hits: i64) -> Method {
        let answered = [
            (cache_hits > 0, Method::Fts5),
            (search_hits > 0, Method::Search),
            (vector_hits > 0, Method::Vector),
        ];
        let count = answered.iter().filter(|(hit, _)| *hit).count();
        match count {
            0 | 1 => answered
                .iter()
                .find(|(hit, _)| *hit)
                .map(|(_, method)| *method)
                .unwrap_or(Method::Fts5),
            _ => Method::Hybrid,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Method::Hybrid => "hybrid",
            Method::Search => "search",
            Method::Vector => "vector",
            Method::Fts5 => "fts5",
        }
    }
}

/// Fuse the legs by reciprocal rank.
///
/// One pass over all three legs: a page is created the first time it is seen and its score
/// accumulates every time it is seen again. The sort is stable and the cache leg is walked first, so
/// a tie keeps the cache result ahead.
pub fn fuse(cache: &[LegHit], web: &[LegHit], vector: &[LegHit]) -> Vec<SimilarResult> {
    let mut results: Vec<SimilarResult> = Vec::new();
    let mut scores: Vec<f64> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();

    for (leg, hits) in Leg::ALL.into_iter().zip([cache, web, vector]) {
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
///
/// The embedding notice distinguishes the two absences: no service configured at all, and a service
/// configured with an empty table. The second has an action (`ferret embed`); the first does not.
fn cold_start(census: &Census, weak: bool) -> String {
    const NO_EMBEDDINGS: &str = "Embeddings unavailable or index empty (cached pages have not been \
                                 embedded yet). Falling back to FTS5 keyword ranking.";
    const EMPTY_INDEX: &str = "The embedding service is configured but the vector table is empty; \
                              run `ferret embed` to embed cached pages. Falling back to FTS5 \
                              keyword ranking.";
    const WEAK: &str = "The top result is a weak match; per-result relevance_score is the raw fused \
                        score so callers see actual signal strength.";

    let mut notes: Vec<String> = vec![
        if census.embedding_available {
            String::new()
        } else if census.embedding_configured {
            EMPTY_INDEX.to_string()
        } else {
            NO_EMBEDDINGS.to_string()
        }
        .trim()
        .to_string(),
    ]
    .into_iter()
    .filter(|note| !note.is_empty())
    .collect();
    if census.cache_hits > 0 && census.cache_hits < THIN_CACHE_HITS {
        notes.push(format!(
            "Only {} cache matches for this concept query (cache has {} pages overall). Enable \
             include_web=true or crawl relevant sources to corroborate.",
            census.cache_hits, census.cache_size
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
    vector_hits: i64,
    cache_size: i64,
    seeded: bool,
    /// A service is configured and the table has vectors for it.
    embedding_available: bool,
    /// A service is configured, whether or not the table has anything.
    embedding_configured: bool,
}

/// Assemble the payload.
fn output(results: Vec<SimilarResult>, census: &Census, total_time_ms: u64) -> FindSimilarOutput {
    // No results is not a weak match: there is nothing to call weak, and the advisory already says
    // the index is empty. Capture `f04` is the case — an empty answer carries only the first notice.
    let weak = results
        .first()
        .is_some_and(|result| result.relevance_score < WEAK_TOP_SCORE);
    FindSimilarOutput {
        cold_start: cold_start(census, weak),
        results,
        method: Method::of(census.cache_hits, census.search_hits, census.vector_hits)
            .as_str()
            .to_string(),
        cache_hits: census.cache_hits,
        search_hits: census.search_hits,
        embedding_available: census.embedding_available,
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

/// The text a seed page is embedded as: its title, then the opening of its body.
///
/// Bounded because the seed's whole body is not what "similar to this page" means — the opening is
/// the part that says what the page is about, and a service charges for the rest.
fn seed_text(seed: &Seed) -> String {
    const MAX_BODY_CHARS: usize = 2_000;
    let mut text = String::new();
    if !seed.title.trim().is_empty() {
        text.push_str(seed.title.trim());
        text.push('\n');
    }
    let body = seed.markdown.trim();
    if body.len() <= MAX_BODY_CHARS {
        text.push_str(body);
    } else {
        let mut end = MAX_BODY_CHARS;
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        text.push_str(&body[..end]);
    }
    text
}

/// The vector leg: embed the concept (or the seed page), then scan the local table.
///
/// The scan is brute force. `sqlite-vec` is a loadable native extension this build does not ship,
/// and at the scale a personal cache reaches the difference is microseconds — while the arithmetic
/// stays inspectable. A negative cosine is not a similar page, so the leg keeps only positive
/// similarity; a table with no vectors contributes nothing rather than a zero-scored list.
async fn vector_leg(
    store: Option<&Store>,
    embedder: Option<&EmbeddingClient>,
    request: &SimilarRequest,
    seed: Option<&Seed>,
) -> Vec<LegHit> {
    // The table is part of the local store, so `include_cache=false` excludes it too: a caller
    // asking for the web only did not ask for this machine's pages by another route.
    if !request.include_cache {
        return Vec::new();
    }
    let (Some(store), Some(embedder)) = (store, embedder) else {
        return Vec::new();
    };
    let text = match request.concept_text() {
        Some(concept) => concept.to_string(),
        None => seed.map(seed_text).unwrap_or_default(),
    };
    if text.trim().is_empty() {
        return Vec::new();
    }
    let model = embedder.model_id();
    let vectors = match store.vectors(&model) {
        Ok(vectors) => vectors,
        Err(error) => {
            tracing::warn!(error = %error, "could not read the vector table");
            return Vec::new();
        }
    };
    if vectors.is_empty() {
        return Vec::new();
    }
    let query = match embedder.embed(std::slice::from_ref(&text)).await {
        Ok(mut vectors) if vectors.len() == 1 => vectors.remove(0),
        Ok(_) => {
            tracing::warn!("the embedding service returned the wrong number of vectors");
            return Vec::new();
        }
        Err(error) => {
            // A failed embed is a degraded leg, not a failed tool: the other legs still answer,
            // and `cold_start` already says what the answer does not rest on.
            tracing::warn!(error = %error, "could not embed the find-similar query");
            return Vec::new();
        }
    };

    let mut scored: Vec<(f64, &ferret_store::StoredVector)> = vectors
        .iter()
        .map(|stored| (cosine(&query, &stored.vector), stored))
        .filter(|(score, _)| *score > 0.0)
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored
        .into_iter()
        .filter(|(_, stored)| !is_seed(seed, &stored.url))
        .take(request.max_results * 2)
        .map(|(_, stored)| LegHit {
            url: stored.url.clone(),
            title: stored.title.clone(),
        })
        .collect()
}

/// Run a `find-similar` request over the legs this install has.
pub async fn run(
    request: &SimilarRequest,
    service: &crate::SearchService,
    store: Option<&Store>,
    embedder: Option<&EmbeddingClient>,
) -> FindSimilarOutput {
    let started = Instant::now();

    // A URL seed contributes its own text to the key terms when it is cached. The seed itself is
    // excluded from every leg: a page is not similar to itself.
    let seed = seed_from_cache(store, request.url.as_deref());
    let expression = fts_query(&key_terms(request, seed.as_ref()));

    let (cache, cache_size) = cache_leg(store, &expression, request, seed.as_ref());
    let web = web_leg(service, request, seed.as_ref()).await;
    let vector = vector_leg(store, embedder, request, seed.as_ref()).await;

    let embedding_available = match (store, embedder) {
        (Some(store), Some(embedder)) => store
            .vector_count(&embedder.model_id())
            .map(|count| count > 0)
            .unwrap_or(false),
        _ => false,
    };
    let census = Census {
        cache_hits: cache.len() as i64,
        search_hits: web.len() as i64,
        vector_hits: vector.len() as i64,
        cache_size,
        seeded: seed.is_some(),
        embedding_available,
        embedding_configured: embedder.is_some(),
    };
    let results: Vec<SimilarResult> = filter_domains(fuse(&cache, &web, &vector), request)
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
            vector_hits: 0,
            cache_size: 51,
            seeded: false,
            embedding_available: false,
            embedding_configured: false,
        }
    }

    #[test]
    fn a_page_found_by_both_legs_outranks_one_found_by_either() {
        let fused = fuse(
            &[hit("https://a.example/")],
            &[hit("https://b.example/"), hit("https://a.example/")],
            &[],
        );
        assert_eq!(fused[0].url, "https://a.example/");
        assert!(fused[0].match_signals.fused_score > fused[1].match_signals.fused_score);
        assert_eq!(fused[0].source, "cache", "the first leg that returned it");
    }

    /// The scores are raw RRF contributions, not normalised: a top hit is 1/61.
    #[test]
    fn the_score_is_the_raw_fused_signal() {
        let fused = fuse(&[hit("https://a.example/")], &[], &[]);
        assert!((fused[0].relevance_score - 1.0 / 61.0).abs() < 1e-12);
        assert_eq!(fused[0].match_signals.fts5_rank, Some(1));
    }

    #[test]
    fn ranks_continue_down_each_leg() {
        let fused = fuse(
            &[hit("https://a.example/"), hit("https://b.example/")],
            &[],
            &[],
        );
        let ranks: Vec<Option<i64>> = fused.iter().map(|r| r.match_signals.fts5_rank).collect();
        assert_eq!(ranks, vec![Some(1), Some(2)]);
    }

    #[test]
    fn a_search_only_result_has_no_fts5_rank() {
        let fused = fuse(&[], &[hit("https://a.example/")], &[]);
        assert_eq!(fused[0].source, "search");
        assert!(fused[0].match_signals.fts5_rank.is_none());
    }

    #[test]
    fn markdown_is_stripped_by_default() {
        let fused = fuse(&[hit("https://a.example/")], &[], &[]);
        assert_eq!(fused[0].markdown, "");
    }

    #[test]
    fn domain_filters_apply_to_both_sides() {
        let results = fuse(
            &[hit("https://keep.example/a"), hit("https://drop.example/b")],
            &[],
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
        let results = fuse(&[hit("https://drop.example/b")], &[], &[]);
        let mut request = SimilarRequest::concept("q");
        request.exclude_domains = vec!["drop.example".to_string()];
        assert!(filter_domains(results, &request).is_empty());

        // Listed by both: still gone.
        let results = fuse(&[hit("https://drop.example/b")], &[], &[]);
        let mut request = SimilarRequest::concept("q");
        request.include_domains = vec!["drop.example".to_string()];
        request.exclude_domains = vec!["drop.example".to_string()];
        assert!(filter_domains(results, &request).is_empty());
    }

    #[test]
    fn the_method_names_its_strongest_leg() {
        assert_eq!(Method::of(3, 0, 0).as_str(), "fts5");
        assert_eq!(Method::of(0, 3, 0).as_str(), "search");
        assert_eq!(Method::of(0, 0, 3).as_str(), "vector");
        assert_eq!(Method::of(3, 3, 0).as_str(), "hybrid");
        assert_eq!(Method::of(0, 3, 3).as_str(), "hybrid");
        assert_eq!(Method::of(3, 3, 3).as_str(), "hybrid");
        assert_eq!(Method::of(0, 0, 0).as_str(), "fts5");
    }

    #[test]
    fn a_vector_hit_is_sourced_to_the_vector_leg() {
        let fused = fuse(&[], &[], &[hit("https://a.example/")]);
        assert_eq!(fused[0].source, "vector");
        assert!(fused[0].match_signals.fts5_rank.is_none());
    }

    #[test]
    fn a_page_on_all_three_legs_accumulates_every_contribution() {
        let fused = fuse(
            &[hit("https://a.example/")],
            &[hit("https://a.example/")],
            &[hit("https://a.example/")],
        );
        assert!((fused[0].relevance_score - 3.0 / 61.0).abs() < 1e-12);
    }

    #[test]
    fn a_thin_cache_says_so() {
        let notice = cold_start(&census(2, 0), false);
        assert!(notice.contains("Only 2 cache matches"));
        assert!(notice.contains("51 pages"));
        assert!(
            notice.starts_with("Embeddings unavailable"),
            "the first cause is named first"
        );
    }

    #[test]
    fn a_weak_top_match_says_so() {
        assert!(cold_start(&census(3, 0), true).contains("weak match"));
        assert!(!cold_start(&census(3, 0), false).contains("weak match"));
    }

    /// A configured service with an empty table has an action, and says which one.
    #[test]
    fn an_empty_vector_table_names_the_backfill() {
        let mut configured = census(0, 0);
        configured.embedding_configured = true;
        let notice = cold_start(&configured, false);
        assert!(notice.contains("ferret embed"), "{notice}");
        assert!(!notice.contains("Embeddings unavailable"), "{notice}");
    }

    /// With vectors present, the embedding notice is gone entirely.
    #[test]
    fn an_available_vector_leg_is_not_an_absence() {
        let mut available = census(0, 0);
        available.embedding_configured = true;
        available.embedding_available = true;
        let notice = cold_start(&available, false);
        assert!(notice.is_empty(), "{notice}");
    }

    #[test]
    fn the_thin_cache_notice_counts_cache_hits_not_results() {
        // Two cache hits, and a limit that would have returned only one of them.
        let results = fuse(&[hit("https://a.example/")], &[], &[]);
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

    #[test]
    fn embedding_availability_is_reported_honestly() {
        let mut available = census(0, 0);
        available.embedding_configured = true;
        available.embedding_available = true;
        assert!(output(Vec::new(), &available, 5).embedding_available);
        assert!(!output(Vec::new(), &census(0, 0), 5).embedding_available);
    }
}
