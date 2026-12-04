//! Scoring components, kept pure so their behaviour is testable without a network.
//!
//! These are deliberately simple in this change. What matters for `m0` is that
//! every result carries a decomposition a caller can read, and that the numbers
//! are bounded and monotone in the obvious way. `m2` refines the components; the
//! shape does not change.

/// Weight of a title match relative to a snippet match.
const TITLE_WEIGHT: f64 = 2.0;

/// Hosts whose pages are fetched far more often than they are read as answers.
const LOW_QUALITY_HOSTS: &[&str] = &[
    "pinterest.com",
    "quora.com",
    "answers.yahoo.com",
    "w3schools.com",
];

/// Terms that carry no discriminating power for alignment.
const STOPWORDS: &[&str] = &[
    "a", "an", "the", "and", "or", "of", "for", "to", "in", "on", "at", "is", "are", "was", "were",
    "be", "been", "it", "its", "this", "that", "with", "how", "what", "why", "when", "do", "does",
    "did", "i", "you", "we", "they", "vs", "from", "by", "as", "can", "should",
];

fn content_terms(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-' && c != '+')
        .filter(|t| t.len() > 1 && !STOPWORDS.contains(t))
        .map(str::to_string)
        .collect()
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
}

/// Source quality in `(0, 1]`.
///
/// Three signals only: transport security, an explicit low-quality host list, and
/// whether the host looks like a domain rather than an IP. Kept small on purpose —
/// a quality score nobody can explain is a quality score nobody can debug.
pub fn domain_quality(url: &str) -> f64 {
    let Some(host) = host_of(url) else {
        return 0.5;
    };
    if LOW_QUALITY_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
    {
        return 0.6;
    }
    let mut score = 1.0;
    if !url.starts_with("https://") {
        score *= 0.85;
    }
    // A bare IPv4 literal is rarely an answer worth ranking first.
    if host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        score *= 0.7;
    }
    score
}

/// How much of the query actually appears in the result, in `[0, 1]`.
///
/// A title match counts double a snippet match, and terms are matched as prefixes
/// so `parse` aligns with `parsing`. Returns `0.0` for a query with no content
/// terms, which the caller must treat as "no signal", not "no match".
pub fn lexical_alignment(query: &str, title: &str, snippet: &str) -> f64 {
    let terms = content_terms(query);
    if terms.is_empty() {
        return 0.0;
    }
    let title_l = title.to_lowercase();
    let snippet_l = snippet.to_lowercase();

    let mut score = 0.0;
    let mut weight = 0.0;
    for term in &terms {
        weight += TITLE_WEIGHT + 1.0;
        if title_l.contains(term.as_str()) {
            score += TITLE_WEIGHT;
        }
        if snippet_l.contains(term.as_str()) {
            score += 1.0;
        }
    }
    (score / weight).clamp(0.0, 1.0)
}

/// Recency multiplier for a dated result.
///
/// Fixed at `1.0` in this change: temporal intent arrives with the date-aware
/// verticals in `m2`, and a recency boost without intent would promote new pages
/// over correct ones for evergreen queries.
pub fn recency_multiplier(_published_date: Option<&str>) -> f64 {
    1.0
}

/// True when a result shares too little with the query to be about it.
///
/// Used as the off-query guard: an engine that answers with unrelated pages is
/// worse than an engine that answers with nothing, because the unrelated pages
/// consume the pool's ranking budget.
pub fn is_off_query(query: &str, title: &str, snippet: &str) -> bool {
    let terms = content_terms(query);
    if terms.is_empty() {
        return false;
    }
    lexical_alignment(query, title, snippet) < 0.15
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_match_scores_higher_than_a_snippet_match() {
        let in_title = lexical_alignment("redis persistence", "redis persistence guide", "");
        let in_snippet = lexical_alignment("redis persistence", "", "a guide to redis persistence");
        assert!(in_title > in_snippet, "{in_title} vs {in_snippet}");
    }

    #[test]
    fn perfect_alignment_is_one() {
        assert_eq!(lexical_alignment("redis", "redis", "redis"), 1.0);
    }

    #[test]
    fn no_overlap_is_zero() {
        assert_eq!(
            lexical_alignment("redis persistence", "garden furniture", "sofas"),
            0.0
        );
    }

    #[test]
    fn alignment_is_bounded() {
        let q = "a b c d e f";
        let v = lexical_alignment(q, "a b c d e f", "a b c d e f");
        assert!((0.0..=1.0).contains(&v), "{v}");
    }

    #[test]
    fn a_query_of_only_stopwords_has_no_signal() {
        assert_eq!(lexical_alignment("how to", "how to do it", "how to"), 0.0);
    }

    #[test]
    fn https_scores_at_least_as_well_as_http() {
        let https = domain_quality("https://example.com/x");
        let http = domain_quality("http://example.com/x");
        assert!(https >= http);
    }

    #[test]
    fn a_listed_low_quality_host_is_penalised() {
        assert!(
            domain_quality("https://www.w3schools.com/x") < domain_quality("https://example.com/x")
        );
    }

    #[test]
    fn an_off_query_result_is_detected() {
        assert!(is_off_query(
            "redis persistence",
            "garden furniture",
            "sofas and chairs"
        ));
        assert!(!is_off_query(
            "redis persistence",
            "Redis persistence explained",
            "AOF and RDB"
        ));
    }
}
