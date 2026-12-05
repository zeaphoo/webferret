//! Merging raw engine results into one page per URL.
//!
//! Transcribed from the reference's `search/dedup.ts`, which `research` and `agent` both use —
//! `search` does not, because it fuses by reciprocal rank instead of merging on identity. The
//! difference is the question being asked: fusion asks "what order did the engines put these
//! in", merging asks "how many of them independently found this page".
//!
//! # The score is rank-derived
//!
//! This port's adapters do not produce a `relevance_score` the way the reference's do, so
//! [`rank_score`] converts a position in one engine's list into `1 / (60 + rank)` — the same
//! constant (`RRF_K`) that search's fusion uses, so the two paths agree on scale. Absolute
//! values therefore differ from the reference's; see `ferret_research::rank` for what that costs
//! and where.

use std::collections::HashMap;

use ferret_store::normalize_url;

/// One page, after merging. The unit every later stage works on.
#[derive(Debug, Clone, PartialEq)]
pub struct MergedResult {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub relevance_score: f64,
    pub engines: Vec<String>,
    pub published_date: Option<String>,
}

/// What an adapter reported, before merging.
#[derive(Debug, Clone, PartialEq)]
pub struct RawHit {
    pub engine: String,
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub relevance_score: f64,
    pub published_date: Option<String>,
}

/// RRF's constant, reused as the rank→score map so the two ranking paths agree on scale.
pub const RRF_K: f64 = 60.0;

/// A page's score from its position in one engine's list.
pub fn rank_score(rank: u32) -> f64 {
    1.0 / (RRF_K + rank as f64)
}

/// Merge on the normalised URL: highest score wins, engines accumulate, first spelling wins.
pub fn deduplicate(results: Vec<RawHit>) -> Vec<MergedResult> {
    let mut order: Vec<String> = Vec::new();
    let mut by_key: HashMap<String, MergedResult> = HashMap::new();

    for raw in results {
        let key = normalize_url(&raw.url);
        match by_key.get_mut(&key) {
            Some(existing) => {
                if raw.relevance_score > existing.relevance_score {
                    existing.relevance_score = raw.relevance_score;
                    existing.title = raw.title.clone();
                    existing.snippet = raw.snippet.clone();
                }
                if raw.published_date.is_some() && existing.published_date.is_none() {
                    existing.published_date = raw.published_date.clone();
                }
                if !existing.engines.iter().any(|e| e == &raw.engine) {
                    existing.engines.push(raw.engine.clone());
                }
            }
            None => {
                order.push(key.clone());
                by_key.insert(
                    key,
                    MergedResult {
                        title: raw.title,
                        url: raw.url,
                        snippet: raw.snippet,
                        relevance_score: raw.relevance_score,
                        engines: vec![raw.engine],
                        published_date: raw.published_date,
                    },
                );
            }
        }
    }

    let mut merged: Vec<MergedResult> = order
        .into_iter()
        .filter_map(|key| by_key.remove(&key))
        .collect();
    merged.sort_by(|a, b| {
        b.relevance_score
            .partial_cmp(&a.relevance_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    merged
}

pub fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_lowercase()))
}

pub fn normalize_domain(domain: &str) -> String {
    domain
        .trim_end_matches('/')
        .to_lowercase()
        .trim_start_matches("www.")
        .to_string()
}

pub fn domain_matches(hostname: &str, domain: &str) -> bool {
    let normalized = normalize_domain(domain);
    hostname == normalized || hostname.ends_with(&format!(".{normalized}"))
}

/// Include/exclude by host, matching on label boundaries so `notexample.com` is not
/// `example.com`.
pub fn filter_by_domains(
    results: Vec<MergedResult>,
    include: &[String],
    exclude: &[String],
) -> Vec<MergedResult> {
    if include.is_empty() && exclude.is_empty() {
        return results;
    }
    results
        .into_iter()
        .filter(|r| {
            let Some(host) = host_of(&r.url) else {
                return include.is_empty();
            };
            if !include.is_empty() && !include.iter().any(|d| domain_matches(&host, d)) {
                return false;
            }
            if exclude.iter().any(|d| domain_matches(&host, d)) {
                return false;
            }
            true
        })
        .collect()
}
