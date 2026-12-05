//! `find-similar`: pages that match each other, from the cache and from the web.
//!
//! The reference's version is a hybrid retriever — FTS5 over the cache, embeddings over the
//! same pages, and a web search — fused by reciprocal rank. This port has two of the three
//! legs and says so in the payload: `embedding_available: false` and a `cold_start` notice,
//! which is exactly what the reference reports when it has no index either.
//!
//! Two details are the reference's and are easy to get wrong:
//!
//! 1. **`relevance_score` is the raw fused score**, not a normalised one. A top result is
//!    `1/61`, not `1.0`. Normalising here would make a weak match look strong, which is the
//!    opposite of what a "find similar" caller is asking about.
//! 2. **The cache leg and the web leg are fused with `k = 60`**, so a page found by both
//!    scores about twice a page found by one.

use ferret_core::types::find_similar::{FindSimilarOutput, MatchSignals, SimilarResult};

use crate::key_terms::{concept_terms, extract_key_terms, fts_query};

/// Reciprocal-rank constant, the same as everywhere else in this project.
const RRF_K: f64 = 60.0;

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

    fn query_terms(&self, seed: Option<&SeedDocument<'_>>) -> Vec<String> {
        match (
            self.concept.as_deref().filter(|c| !c.trim().is_empty()),
            seed,
        ) {
            (Some(concept), _) => concept_terms(concept),
            (None, Some(doc)) => extract_key_terms(doc.markdown, doc.title),
            (None, None) => Vec::new(),
        }
    }
}

/// The document a `url` seed names, when it is already cached.
#[derive(Debug, Clone, Copy)]
pub struct SeedDocument<'a> {
    pub url: &'a str,
    pub title: &'a str,
    pub markdown: &'a str,
}

/// One candidate from a leg, before fusion.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub url: String,
    pub title: String,
    pub markdown: String,
    pub from_cache: bool,
}

/// Fuse the legs by reciprocal rank.
///
/// The order of the legs is the tie-break: a page ranked first in the cache leg and first in
/// the web leg gets both contributions, and a page only in one gets one.
pub fn fuse(cache: &[Candidate], web: &[Candidate], query: &str) -> Vec<SimilarResult> {
    let mut results: Vec<SimilarResult> = Vec::new();
    let mut scores: Vec<(String, f64)> = Vec::new();

    for (leg_rank_index, leg) in [cache, web].iter().enumerate() {
        for (rank, candidate) in leg.iter().enumerate() {
            let contribution = 1.0 / (RRF_K + rank as f64 + 1.0);
            match scores.iter_mut().find(|(url, _)| *url == candidate.url) {
                Some((_, score)) => *score += contribution,
                None => scores.push((candidate.url.clone(), contribution)),
            }
            if !results.iter().any(|r| r.url == candidate.url) {
                results.push(SimilarResult {
                    url: candidate.url.clone(),
                    title: candidate.title.clone(),
                    // The reference strips markdown unless the caller asks for it; the
                    // evidence excerpt is what carries the matched text.
                    markdown: String::new(),
                    relevance_score: 0.0,
                    source: if candidate.from_cache {
                        "cache"
                    } else {
                        "search"
                    }
                    .to_string(),
                    match_signals: MatchSignals {
                        fts5_rank: None,
                        fused_score: 0.0,
                    },
                });
            }
            // Per-leg rank, for the caller who wants to see which leg found it.
            if leg_rank_index == 0
                && candidate.from_cache
                && let Some(result) = results.iter_mut().find(|r| r.url == candidate.url)
            {
                result.match_signals.fts5_rank = Some(rank as i64 + 1);
            }
        }
    }

    for result in &mut results {
        let score = scores
            .iter()
            .find(|(url, _)| *url == result.url)
            .map(|(_, s)| *s)
            .unwrap_or(0.0);
        result.match_signals.fused_score = score;
        // The raw fused score, deliberately not normalised.
        result.relevance_score = score;
    }
    results.sort_by(|a, b| {
        b.relevance_score
            .partial_cmp(&a.relevance_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let _ = query;
    results
}

/// Keep only results inside the domain filters, when any were given.
pub fn filter_domains(results: Vec<SimilarResult>, request: &SimilarRequest) -> Vec<SimilarResult> {
    results
        .into_iter()
        .filter(|r| {
            let host = url::Url::parse(&r.url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_default();
            let matches = |list: &[String]| {
                list.iter()
                    .any(|d| host == *d || host.ends_with(&format!(".{d}")))
            };
            if !request.include_domains.is_empty() && !matches(&request.include_domains) {
                return false;
            }
            if matches(&request.exclude_domains) {
                return false;
            }
            true
        })
        .collect()
}

/// The `cold_start` advisory the reference emits when its answer rests on a thin signal.
///
/// Two cases are detectable here and both are the reference's: no embedding index at all,
/// and a cache with suspiciously few matches for the query. The text names the knob it
/// would be tuned with, because an advisory that does not say what to change is noise.
pub fn cold_start(cache_hits: usize, cache_size: i64, weak: bool) -> String {
    let mut notes: Vec<String> = vec![
        "Embeddings unavailable or index empty (cached pages have not been embedded yet). \
         Falling back to FTS5 keyword ranking."
            .to_string(),
    ];
    if cache_hits > 0 && cache_hits < 3 {
        notes.push(format!(
            "Only {cache_hits} cache matches for this concept query (cache has {cache_size} \
             pages overall). Enable include_web=true or crawl relevant sources to corroborate."
        ));
    }
    if weak {
        notes.push(
            "The top result is a weak match; per-result relevance_score is the raw fused \
             score so callers see actual signal strength."
                .to_string(),
        );
    }
    notes.join(" ")
}

/// Assemble the payload.
#[allow(clippy::too_many_arguments)]
pub fn output(
    results: Vec<SimilarResult>,
    method: &str,
    cache_hits: i64,
    search_hits: i64,
    cache_size: i64,
    cache_seeded: bool,
    total_time_ms: u64,
) -> FindSimilarOutput {
    let weak = results
        .first()
        .map(|r| r.relevance_score < 0.02)
        .unwrap_or(true);
    let cold_start = cold_start(results.len(), cache_size, weak);
    FindSimilarOutput {
        results,
        method: method.to_string(),
        cache_hits,
        search_hits,
        embedding_available: false,
        cold_start,
        cache_seeded: cache_seeded.then_some(true),
        total_time_ms,
        response_time_ms: total_time_ms,
        evidence: None,
    }
}

/// Which leg a response reports as having answered.
pub fn method_of(cache_hits: i64, search_hits: i64) -> &'static str {
    match (cache_hits > 0, search_hits > 0) {
        (true, true) | (false, true) => {
            if cache_hits > 0 && search_hits > 0 {
                "hybrid"
            } else {
                "search"
            }
        }
        // The reference's method names its strongest leg, not the fact that it fell back:
        // without an embedding index the answer is FTS5, and it says so.
        _ => "fts5",
    }
}

/// Run a `find-similar` request over the two legs this build has.
///
/// The cache leg is a full-text query over the mutool store; the web leg is an ordinary
/// search. Both are fused by reciprocal rank, and the payload says which legs answered.
pub async fn run(
    request: &SimilarRequest,
    service: &crate::SearchService,
    store: Option<&ferret_store::Store>,
) -> FindSimilarOutput {
    let started = std::time::Instant::now();

    // A URL seed contributes its own text to the key terms when it is cached; the seed
    // itself is excluded from the results, because a page is not similar to itself.
    let seed_owned: Option<(String, String, String)> = request.url.as_deref().and_then(|url| {
        let store = store?;
        let row = store.get_content(url).ok().flatten()?;
        Some((
            row.url.clone(),
            row.title.clone().unwrap_or_default(),
            row.markdown.clone().unwrap_or_default(),
        ))
    });
    let seed: Option<SeedDocument<'_>> =
        seed_owned
            .as_ref()
            .map(|(url, title, markdown)| SeedDocument {
                url,
                title,
                markdown,
            });
    let terms = request.query_terms(seed.as_ref());
    let expression = fts_query(&terms);

    let mut cache_candidates: Vec<Candidate> = Vec::new();
    let mut cache_size = 0i64;
    if request.include_cache
        && let Some(store) = store
        && !expression.is_empty()
    {
        cache_size = store.stats().map(|s| s.pages).unwrap_or(0);
        if let Ok(rows) = store.query_content(&expression, request.max_results * 2) {
            for row in rows {
                if seed.is_some_and(|s| s.url == row.url) {
                    continue;
                }
                cache_candidates.push(Candidate {
                    url: row.url,
                    title: row.title.unwrap_or_default(),
                    markdown: row.markdown.unwrap_or_default(),
                    from_cache: true,
                });
            }
        }
    }

    let mut web_candidates: Vec<Candidate> = Vec::new();
    if request.include_web {
        let query = request
            .concept
            .clone()
            .or_else(|| seed.map(|s| s.title.to_string()))
            .unwrap_or_default();
        if !query.trim().is_empty() {
            let mut search_request = crate::SearchRequest::new(query);
            search_request.max_results = request.max_results;
            let output = service.search(search_request).await;
            for item in output.results {
                if seed.is_some_and(|s| s.url == item.url) {
                    continue;
                }
                web_candidates.push(Candidate {
                    url: item.url,
                    title: item.title,
                    markdown: String::new(),
                    from_cache: false,
                });
            }
        }
    }

    let cache_hits = cache_candidates.len() as i64;
    let search_hits = web_candidates.len() as i64;
    let query = request.concept.clone().unwrap_or_default();
    let fused = fuse(&cache_candidates, &web_candidates, &query);
    let filtered = filter_domains(fused, request);
    let results: Vec<SimilarResult> = filtered.into_iter().take(request.max_results).collect();

    output(
        results,
        method_of(cache_hits, search_hits),
        cache_hits,
        search_hits,
        cache_size,
        false,
        started.elapsed().as_millis() as u64,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(url: &str, from_cache: bool) -> Candidate {
        Candidate {
            url: url.to_string(),
            title: url.to_string(),
            markdown: "body".to_string(),
            from_cache,
        }
    }

    #[test]
    fn a_page_found_by_both_legs_outranks_one_found_by_either() {
        let cache = vec![candidate("https://a.example/", true)];
        let web = vec![
            candidate("https://b.example/", false),
            candidate("https://a.example/", false),
        ];
        let fused = fuse(&cache, &web, "q");
        assert_eq!(fused[0].url, "https://a.example/");
        assert!(fused[0].match_signals.fused_score > fused[1].match_signals.fused_score);
    }

    /// The reference's scores are raw RRF contributions, not normalised: a top hit is 1/61.
    #[test]
    fn the_score_is_the_raw_fused_signal() {
        let fused = fuse(&[candidate("https://a.example/", true)], &[], "q");
        assert!((fused[0].relevance_score - 1.0 / 61.0).abs() < 1e-12);
        assert_eq!(fused[0].match_signals.fts5_rank, Some(1));
    }

    #[test]
    fn a_search_only_result_has_no_fts5_rank() {
        let fused = fuse(&[], &[candidate("https://a.example/", false)], "q");
        assert_eq!(fused[0].source, "search");
        assert!(fused[0].match_signals.fts5_rank.is_none());
    }

    #[test]
    fn markdown_is_stripped_by_default() {
        let fused = fuse(&[candidate("https://a.example/", true)], &[], "q");
        assert_eq!(
            fused[0].markdown, "",
            "the reference strips it unless asked"
        );
    }

    #[test]
    fn domain_filters_apply_to_both_sides() {
        let results = fuse(
            &[
                candidate("https://keep.example/a", true),
                candidate("https://drop.example/b", true),
            ],
            &[],
            "q",
        );
        let mut request = SimilarRequest::concept("q");
        request.include_domains = vec!["keep.example".to_string()];
        let filtered = filter_domains(results, &request);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].url, "https://keep.example/a");
    }

    #[test]
    fn an_exclude_filter_wins() {
        let results = fuse(&[candidate("https://drop.example/b", true)], &[], "q");
        let mut request = SimilarRequest::concept("q");
        request.exclude_domains = vec!["drop.example".to_string()];
        assert!(filter_domains(results, &request).is_empty());
    }

    #[test]
    fn the_method_names_its_strongest_leg() {
        assert_eq!(method_of(3, 0), "fts5");
        assert_eq!(method_of(0, 3), "search");
        assert_eq!(method_of(3, 3), "hybrid");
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
}
