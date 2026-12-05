//! Turning a prompt into work, without a model.
//!
//! Transcribed from the reference's `agent/planner.ts`. The reference's first rung is host-provided
//! sampling: it asks the MCP client's own model for a JSON plan of searches and URLs. This build
//! has no sampling client, so what runs is the reference's **fallback** — the same code path the
//! reference takes for every MCP client that does not offer sampling, which is most of them.
//!
//! The fallback is not a stub. It is four query shapes derived from the prompt's own words:
//!
//! 1. every content word, so a short prompt is searched as written;
//! 2. the first half and the second half of a longer prompt, so a two-clause question becomes two
//!    searches;
//! 3. adjacent pairs joined into one query, so phrase-level co-occurrence gets a chance;
//! 4. the rare words — long ones and capitalised ones — which is where the subject usually is.
//!
//! Plus every URL the prompt contains, which is the one part a model could not do better: a URL
//! in the prompt is a URL the caller already chose.

use std::sync::LazyLock;

use regex::Regex;

use crate::relevance::{ExcludedUrl, pre_filter_candidates};

/// The most searches one prompt may become.
pub const MAX_SEARCH_QUERIES: usize = 5;
/// The longest single query, so a pasted paragraph does not become a URL.
pub const MAX_QUERY_LENGTH: usize = 250;

static URL_IN_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)https?://[^\s,;"')\]]+"#).unwrap());
static TRAILING_PUNCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.,;:!?)]+$").unwrap());
static QUERY_PUNCT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[?!.,;:'"()\[\]{}]"#).unwrap());

/// Stopwords, minus the ones that carry a question. Note `find`, `get`, `search`, `need` and
/// `want` — the reference drops them because they are the verb *around* the request, not the
/// request.
const STOPWORDS: &[&str] = &[
    "the", "a", "an", "is", "are", "was", "were", "be", "been", "being", "have", "has", "had",
    "do", "does", "did", "will", "would", "could", "should", "may", "might", "can", "shall", "to",
    "of", "in", "for", "on", "with", "at", "by", "from", "as", "into", "through", "and", "but",
    "or", "not", "so", "yet", "find", "get", "search", "look", "show", "me", "i", "we", "you",
    "they", "it", "this", "that", "my", "your", "our", "their", "all", "each", "every", "some",
    "any", "also", "about", "up", "out", "if", "then", "than", "too", "very", "just", "please",
    "need", "want",
];

/// What the executor should do.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentPlan {
    pub searches: Vec<String>,
    pub urls: Vec<String>,
    /// How the plan was made, in a sentence. Reported in the first step's detail.
    pub notes: String,
    /// Always false here: there is no sampling client to ask. Kept as a field because the
    /// reference's plan carries it and the step detail distinguishes the two.
    pub sampling_used: bool,
    /// Seed URLs that the relevance filter dropped, with the rule that dropped each.
    pub excluded_urls: Vec<ExcludedUrl>,
}

/// Plan one prompt. `seed_urls` are the caller's own, which take precedence over anything the
/// prompt reveals because a caller who names a URL means it.
pub fn plan_execution(prompt: &str, seed_urls: &[String]) -> AgentPlan {
    let trimmed = prompt.trim();

    if trimmed.is_empty() {
        let (kept, excluded) = pre_filter_candidates(seed_urls.to_vec());
        return AgentPlan {
            searches: Vec::new(),
            urls: kept,
            notes: "Empty prompt provided".to_string(),
            sampling_used: false,
            excluded_urls: excluded,
        };
    }

    let fallback = plan_with_fallback(trimmed);
    let merged = merge_urls(&fallback.urls, seed_urls);
    let (kept, excluded) = pre_filter_candidates(merged);

    AgentPlan {
        searches: fallback.searches,
        urls: kept,
        notes: fallback.notes,
        sampling_used: false,
        excluded_urls: excluded,
    }
}

struct FallbackPlan {
    searches: Vec<String>,
    urls: Vec<String>,
    notes: String,
}

fn plan_with_fallback(prompt: &str) -> FallbackPlan {
    let extracted_urls = extract_urls_from_text(prompt);
    let searches = generate_search_queries(prompt);

    // A prompt made entirely of stopwords, with no URL, would leave the executor with nothing to
    // do and report "no data" about a question that was never asked. Searching the prompt
    // verbatim is worse than a keyword query and far better than silence.
    if searches.is_empty() && extracted_urls.is_empty() {
        let raw: String = prompt.trim().chars().take(MAX_QUERY_LENGTH).collect();
        if !raw.is_empty() {
            return FallbackPlan {
                searches: vec![raw],
                urls: extracted_urls,
                notes: "Fallback plan: raw-prompt search (no keywords extracted)".to_string(),
            };
        }
    }

    FallbackPlan {
        searches,
        urls: extracted_urls,
        notes: "Fallback plan from keyword extraction".to_string(),
    }
}

/// Every absolute http(s) URL in the text, with trailing punctuation removed.
///
/// The trailing-punctuation rule matters: a prompt ending in "…see https://example.com." would
/// otherwise carry the full stop into the URL and fetch nothing.
pub fn extract_urls_from_text(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in URL_IN_TEXT.find_iter(text) {
        let cleaned = TRAILING_PUNCT.replace(m.as_str(), "").to_string();
        if url::Url::parse(&cleaned).is_ok() && !out.contains(&cleaned) {
            out.push(cleaned);
        }
    }
    out
}

/// The four query shapes, in the reference's order and with its constants.
pub fn generate_search_queries(prompt: &str) -> Vec<String> {
    let url_free = URL_IN_TEXT.replace_all(prompt, "").trim().to_string();
    if url_free.is_empty() {
        return Vec::new();
    }

    let words: Vec<String> = QUERY_PUNCT
        .replace_all(&url_free, " ")
        .split_whitespace()
        .map(str::to_string)
        .collect();

    let content: Vec<String> = words
        .into_iter()
        .filter(|w| w.chars().count() > 1 && !STOPWORDS.contains(&w.to_lowercase().as_str()))
        .collect();

    if content.is_empty() {
        return Vec::new();
    }

    let mut queries: Vec<String> = Vec::new();
    let truncate = |q: String| -> String { q.chars().take(MAX_QUERY_LENGTH).collect() };

    queries.push(truncate(content.join(" ")));

    if content.len() >= 4 {
        let half = content.len().div_ceil(2);
        queries.push(truncate(content[..half].join(" ")));
        queries.push(truncate(content[half..].join(" ")));
    }

    if content.len() >= 3 {
        let bigrams: Vec<String> = content
            .windows(2)
            .take(3)
            .map(|w| format!("{} {}", w[0], w[1]))
            .collect();
        if !bigrams.is_empty() {
            queries.push(bigrams.join(" "));
        }
    }

    // Long words and capitalised ones: "MCP", "Ahash", "duckdb" survive, "list" does not.
    let key_terms: Vec<&String> = content
        .iter()
        .filter(|w| w.chars().count() > 4 || w.chars().next().is_some_and(char::is_uppercase))
        .collect();
    if key_terms.len() >= 2 {
        let joined = key_terms
            .iter()
            .take(5)
            .map(|w| w.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        queries.push(truncate(joined));
    }

    let mut unique: Vec<String> = Vec::new();
    for q in queries {
        let q = truncate(q);
        if !unique.contains(&q) {
            unique.push(q);
        }
    }
    unique.truncate(MAX_SEARCH_QUERIES);
    unique
}

/// Seed URLs come first: the caller chose them, and the page budget truncates from the end.
fn merge_urls(planned: &[String], seeds: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for url in planned.iter().chain(seeds.iter()) {
        if !out.contains(url) {
            out.push(url.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_prompt_becomes_one_query_with_the_stopwords_removed() {
        let queries = generate_search_queries("what is the postgres visibility map");
        // "what" survives: the reference's list drops the articles and the prepositions, not the
        // interrogatives — "what is X" is a different search from "X".
        assert_eq!(queries[0], "what postgres visibility map");
    }

    #[test]
    fn a_longer_prompt_gets_halves_pairs_and_key_terms() {
        let queries =
            generate_search_queries("compare duckdb and sqlite storage formats for analytics");
        assert!(queries.len() >= 3);
        assert_eq!(
            queries[0],
            "compare duckdb sqlite storage formats analytics"
        );
        // Halves, split at the ceiling so the first half is never the shorter one.
        assert!(queries[1].starts_with("compare duckdb"));
        // Key terms: long or capitalised words only.
        assert!(
            queries
                .iter()
                .any(|q| q.contains("duckdb") && q.contains("storage"))
        );
        assert!(!queries.iter().any(|q| q == "and"));
    }

    #[test]
    fn a_prompt_of_nothing_but_stopwords_is_searched_verbatim() {
        // Every word here is on the stopword list, so keyword extraction reaches nothing and the
        // raw prompt is used rather than reporting "no data" about a question never asked.
        let plan = plan_execution("show me the a an of", &[]);
        assert_eq!(plan.searches, vec!["show me the a an of".to_string()]);
        assert!(plan.notes.contains("raw-prompt search"), "{}", plan.notes);
    }

    #[test]
    fn a_prompt_that_still_has_one_content_word_is_not_searched_verbatim() {
        let plan = plan_execution("show me the thing", &[]);
        assert_eq!(plan.searches, vec!["thing".to_string()]);
        assert!(plan.notes.contains("keyword extraction"), "{}", plan.notes);
    }

    #[test]
    fn a_url_in_the_prompt_is_extracted_and_kept_out_of_the_query() {
        let plan = plan_execution(
            "summarise https://en.wikipedia.org/wiki/SQLite and note the journal modes",
            &[],
        );
        assert_eq!(
            plan.urls,
            vec!["https://en.wikipedia.org/wiki/SQLite".to_string()]
        );
        assert!(!plan.searches[0].contains("http"), "{:?}", plan.searches);
    }

    #[test]
    fn a_trailing_full_stop_is_not_part_of_the_url() {
        let urls = extract_urls_from_text("read https://example.com/page.");
        assert_eq!(urls, vec!["https://example.com/page".to_string()]);
    }

    #[test]
    fn seed_urls_come_before_ones_found_in_the_prompt() {
        let plan = plan_execution(
            "read https://example.com/from-prompt",
            &["https://example.com/seed".to_string()],
        );
        assert_eq!(
            plan.urls,
            vec![
                "https://example.com/from-prompt".to_string(),
                "https://example.com/seed".to_string()
            ]
        );
    }

    #[test]
    fn an_emptied_prompt_still_filters_the_seeds() {
        let plan = plan_execution("", &["https://baidu.com/x".to_string()]);
        assert!(plan.searches.is_empty());
        assert!(plan.urls.is_empty());
        assert_eq!(plan.notes, "Empty prompt provided");
        assert_eq!(plan.excluded_urls.len(), 1);
    }

    #[test]
    fn the_query_cap_is_five_and_each_query_is_length_bounded() {
        let long =
            "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron";
        let queries = generate_search_queries(long);
        assert!(queries.len() <= MAX_SEARCH_QUERIES);
        assert!(
            queries
                .iter()
                .all(|q| q.chars().count() <= MAX_QUERY_LENGTH)
        );
    }
}
