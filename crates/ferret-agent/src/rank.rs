//! The agent's own ordering of search results, transcribed from `agent/rank.ts`.
//!
//! # What this is for
//!
//! The agent does not go through the core orchestrator, so none of the ranker's brand-collision
//! defences apply to its results. The reference's note names the symptom exactly: a prompt like
//! *"list top 5 open-source MCP servers with stars, language, last commit"* surfaces
//! microsoft.com's "Lists" product and a NASA page about stars, because those pages contain every
//! word of the query. Two multipliers fix most of it:
//!
//! * **Domain quality** — a curated registry of brand hosts and commercial TLDs, MDN's
//!   `/Web/HTML/Element/` pages drifting into a database query, and dictionary hosts answering an
//!   error code. Returns `1.0` for an ordinary host.
//! * **Lexical alignment** — the share of the query's content words that actually appear in the
//!   result's title or snippet. A retail homepage shares none.
//!
//! # Why a second alignment measure, when `ferret_search::score` has one
//!
//! They answer different questions. `ferret_search::score::lexical_alignment` is this port's
//! off-query guard: a weighted title/snippet match used to decide whether an engine answered the
//! question at all, and its threshold is what produced the recorded degradation number. This is
//! the reference's own `lexicalAlignment`: a fraction of unique query tokens, no weights, whose
//! only job is to damp brand collisions in the agent's own ordering. Substituting one for the
//! other would move a number this project has recorded without any evidence it should move, and
//! merging them would silently change search's off-query behaviour — so they stay separate and
//! both are named after what they do. Recorded as a known inconsistency rather than papered over.

use std::sync::LazyLock;

use regex::Regex;

use ferret_core::Vertical;
use ferret_search::dedup::MergedResult;
use ferret_search::intent::{Offset, classify_at, query_has_error_token};

/// Brand hosts that collide with technology names. Kept verbatim: every entry in the reference's
/// list was added because a benchmark capture showed it stealing a result.
const BRAND_DOMAINS: &[&str] = &[
    // "Next" clothing brand (next.js queries)
    "next.co.uk",
    "www.next.co.uk",
    "next.us",
    "www.next.us",
    "next.de",
    "www.next.de",
    "next.ie",
    "www.next.ie",
    "next.com",
    // Big-box retailers
    "amazon.com",
    "www.amazon.com",
    "amazon.co.uk",
    "www.amazon.co.uk",
    "walmart.com",
    "www.walmart.com",
    "target.com",
    "www.target.com",
    "bestbuy.com",
    "www.bestbuy.com",
    "costco.com",
    "kohls.com",
    "macys.com",
    "nordstrom.com",
    "jcpenney.com",
    // General marketplaces
    "ebay.com",
    "www.ebay.com",
    "etsy.com",
    "www.etsy.com",
    "aliexpress.com",
    "wayfair.com",
    // Generic-name brands seen in captures
    "stars.com",
    "lists.app",
];

static COMMERCIAL_TLD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\.(?:shop|store|deals|sale|boutique|fashion|wedding|beauty|salon)$").unwrap()
});

static MDN_HTML_ELEMENT_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)/web/html/element/").unwrap());

/// Database and queue names. When a query mentions one, MDN's HTML-element pages are drifting
/// into the results rather than answering the question.
const DB_LIBRARY_TERMS: &[&str] = &[
    "pgvector",
    "hnsw",
    "postgres",
    "postgresql",
    "redis",
    "mongodb",
    "mongo",
    "mysql",
    "mariadb",
    "sqlite",
    "cockroachdb",
    "cockroach",
    "tigerdata",
    "timescale",
    "elasticsearch",
    "opensearch",
    "clickhouse",
    "duckdb",
    "neon",
    "crunchydata",
    "supabase",
    "planetscale",
    "cassandra",
    "dynamodb",
    "kafka",
    "rabbitmq",
    "qdrant",
    "weaviate",
    "pinecone",
    "milvus",
    "chroma",
    "vespa",
];

static DICTIONARY_HOST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|\.)(?:wiktionary\.org|merriam-webster\.com|dictionary\.com|thesaurus\.com|vocabulary\.com|collinsdictionary\.com|dictionary\.cambridge\.org|(?:[a-z0-9-]+\.)?(?:dictionary|thesaurus|vocabulary|glossary))\b",
    )
    .unwrap()
});

const BRAND_PENALTY: f64 = 0.2;
const MDN_ELEMENT_DRIFT_PENALTY: f64 = 0.1;
const DICTIONARY_ERROR_PENALTY: f64 = 0.25;

/// Stopwords the alignment measure ignores. The reference's list, including the "intent" words
/// (`latest`, `best`, `top`) that a title would otherwise match for free.
const STOPWORDS: &[&str] = &[
    "the", "a", "an", "what", "is", "are", "was", "were", "how", "why", "when", "where", "who",
    "do", "does", "did", "for", "of", "to", "in", "on", "with", "and", "or", "but", "as", "at",
    "by", "from", "into", "about", "than", "this", "that", "these", "those", "it", "its", "be",
    "been", "has", "have", "had", "can", "could", "should", "would", "may", "might", "must",
    "will", "shall", "i", "you", "we", "they", "he", "she", "them", "my", "your", "our", "their",
    "latest", "current", "newest", "recent", "best", "top", "most",
];

fn tokenize_ranking_text(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= 2 && !STOPWORDS.contains(t))
        .map(str::to_string)
        .collect()
}

/// The share of the query's unique content words that appear in the title or snippet.
///
/// `0.0` for a query with no content words, which the caller must read as "no signal" — the
/// multiplier `(0.5 + 0.5 * alignment)` floors that case at half rather than removing the result.
pub fn lexical_alignment(query: &str, title: &str, snippet: &str) -> f64 {
    let q_tokens: Vec<String> = tokenize_ranking_text(query);
    if q_tokens.is_empty() {
        return 0.0;
    }
    let mut doc_tokens: Vec<String> = tokenize_ranking_text(title);
    doc_tokens.extend(tokenize_ranking_text(snippet));
    if doc_tokens.is_empty() {
        return 0.0;
    }
    let overlap = q_tokens
        .iter()
        .filter(|t| doc_tokens.iter().any(|d| d == *t))
        .count();
    overlap as f64 / q_tokens.len() as f64
}

fn is_dictionary_host(host: &str) -> bool {
    DICTIONARY_HOST.is_match(host)
}

fn query_mentions_db_term(query: &str) -> bool {
    tokenize_ranking_text(query)
        .iter()
        .any(|t| DB_LIBRARY_TERMS.contains(&t.as_str()))
}

/// A `0..=1` multiplier for one result URL given the vertical and the query. `1.0` = no penalty.
pub fn domain_quality_score(url: &str, vertical: Vertical, query: &str) -> f64 {
    let Ok(parsed) = url::Url::parse(url) else {
        return 1.0;
    };
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return 1.0;
    };
    let path = parsed.path();

    if host == "developer.mozilla.org"
        && vertical == Vertical::Code
        && MDN_HTML_ELEMENT_PATH.is_match(path)
        && query_mentions_db_term(query)
    {
        return MDN_ELEMENT_DRIFT_PENALTY;
    }

    // Per-result gate: a dictionary host is demoted only for a query carrying an error token, so
    // "reciprocal rank fusion explained" leaves the same host alone.
    if query_has_error_token(query) && is_dictionary_host(&host) {
        return DICTIONARY_ERROR_PENALTY;
    }

    if BRAND_DOMAINS.contains(&host.as_str()) || COMMERCIAL_TLD.is_match(&host) {
        return BRAND_PENALTY;
    }

    // Note deliberately absent: anything the reference's `domainQualityScore` does not penalise.
    // A generic "looks like a shop" heuristic would be this port's invention scoring the agent's
    // sources, which is exactly the kind of quiet opinion a parity project cannot afford.
    1.0
}

/// Apply both multipliers, then sort. Returns a new list; the input order is not preserved
/// because the whole point is to change it.
pub fn rank_agent_search_results(prompt: &str, results: Vec<MergedResult>) -> Vec<MergedResult> {
    if prompt.trim().is_empty() || results.is_empty() {
        return results;
    }
    let vertical = classify_at(prompt, None, Offset::now()).0;
    let mut ranked: Vec<MergedResult> = results
        .into_iter()
        .map(|mut r| {
            let dq = domain_quality_score(&r.url, vertical, prompt);
            let la = lexical_alignment(prompt, &r.title, &r.snippet);
            r.relevance_score *= dq * (0.5 + 0.5 * la);
            r
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.relevance_score
            .partial_cmp(&a.relevance_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(url: &str, title: &str, snippet: &str, score: f64) -> MergedResult {
        MergedResult {
            title: title.to_string(),
            url: url.to_string(),
            snippet: snippet.to_string(),
            relevance_score: score,
            engines: vec!["test".to_string()],
            published_date: None,
        }
    }

    #[test]
    fn an_ordinary_host_is_not_penalised() {
        assert_eq!(
            domain_quality_score("https://example.com/docs", Vertical::General, "rust"),
            1.0
        );
    }

    #[test]
    fn a_brand_host_is_demoted_to_a_fifth() {
        assert_eq!(
            domain_quality_score("https://www.amazon.com/dp/x", Vertical::General, "next.js"),
            0.2
        );
        assert_eq!(
            domain_quality_score("https://something.shop/x", Vertical::General, "shoes"),
            0.2
        );
    }

    #[test]
    fn mdn_element_pages_are_demoted_only_for_a_database_query_in_the_code_vertical() {
        let url = "https://developer.mozilla.org/en-US/docs/Web/HTML/Element/table";
        assert_eq!(
            domain_quality_score(url, Vertical::Code, "pgvector index"),
            0.1
        );
        // Right path, wrong vertical.
        assert_eq!(
            domain_quality_score(url, Vertical::General, "pgvector index"),
            1.0
        );
        // Right everything, no database term in the query.
        assert_eq!(
            domain_quality_score(url, Vertical::Code, "html table element"),
            1.0
        );
    }

    #[test]
    fn a_dictionary_host_is_demoted_only_when_the_query_carries_an_error_token() {
        let url = "https://www.merriam-webster.com/dictionary/permission";
        assert_eq!(
            domain_quality_score(url, Vertical::General, "EACCES permission denied"),
            0.25
        );
        assert_eq!(
            domain_quality_score(url, Vertical::General, "permission models explained"),
            1.0
        );
    }

    #[test]
    fn alignment_counts_the_share_of_content_words_present() {
        // Two of three content words appear ("rust", "async"); "tokio" does not; "what" and "is"
        // are stopwords and count for neither side.
        let la = lexical_alignment(
            "what is rust async tokio",
            "Async Rust",
            "A tour of async runtimes",
        );
        assert!((la - 2.0 / 3.0).abs() < 1e-9, "{la}");
        assert_eq!(lexical_alignment("what is it", "anything", "at all"), 0.0);
        assert_eq!(lexical_alignment("rust", "", ""), 0.0);
    }

    #[test]
    fn a_brand_page_sorts_below_a_relevant_one_that_started_lower() {
        let ranked = rank_agent_search_results(
            "how to structure a rust async runtime",
            vec![
                merged(
                    "https://www.amazon.com/dp/B08",
                    "Rust",
                    "Rust async runtime structure",
                    1.0,
                ),
                merged(
                    "https://tokio.rs/tokio/tutorial",
                    "Tokio tutorial",
                    "async runtime structure",
                    0.9,
                ),
            ],
        );
        assert_eq!(ranked[0].url, "https://tokio.rs/tokio/tutorial");
    }

    #[test]
    fn an_empty_prompt_leaves_the_order_alone() {
        let results = vec![
            merged("https://a.example/x", "a", "a", 0.1),
            merged("https://b.example/x", "b", "b", 0.9),
        ];
        let out = rank_agent_search_results("   ", results.clone());
        assert_eq!(out, results);
    }
}
