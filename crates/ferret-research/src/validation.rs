//! Which candidates may become research sources, transcribed from the reference's
//! `research/source-validation.ts`.
//!
//! Three gates, each answering a different question:
//!
//! * **URL shape** — is this a page at all, or a homepage / a search results page / a LinkedIn
//!   promo? No fetch needed, so it runs first and a rejected candidate frees its slot for the
//!   next-ranked one.
//! * **Score floor** — did the reranker say this is off-topic? Only meaningful when there *is* a
//!   reranker; see [`classify_score_floor`].
//! * **Content** — did the page actually say anything, and does it have anything to do with the
//!   question? Rejects only when it is **both** thin and off-topic: a short on-topic page and a
//!   long off-topic page both survive, because both are usable evidence.
//!
//! Every rejection carries a reason and a stage, and the pipeline surfaces them: a source that
//! was dropped is auditable, not silently swallowed.

/// Below this word count a page can be gated for being thin.
const WORD_FLOOR: usize = 50;
/// At or below this a page is an empty shell, which is a different complaint from off-topic.
const NEAR_EMPTY_WORDS: usize = 10;
/// Fraction of the question's distinct terms that must appear for a thin page to survive.
const OVERLAP_FLOOR: f64 = 0.1;

/// Why a candidate was dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    Homepage,
    Serp,
    SocialPromo,
    LowContent,
    LowOverlap,
    NegativeScore,
    ShellContent,
}

impl RejectReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Homepage => "homepage",
            Self::Serp => "serp",
            Self::SocialPromo => "social-promo",
            Self::LowContent => "low-content",
            Self::LowOverlap => "low-overlap",
            Self::NegativeScore => "negative-score",
            Self::ShellContent => "shell-content",
        }
    }
}

/// Where in the pipeline it was dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectStage {
    UrlShape,
    ContentGate,
    ScoreFloor,
    ShellContent,
}

impl RejectStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UrlShape => "url-shape",
            Self::ContentGate => "content-gate",
            Self::ScoreFloor => "score-floor",
            Self::ShellContent => "shell-content",
        }
    }
}

/// A dropped candidate, with enough information to audit the decision.
#[derive(Debug, Clone, PartialEq)]
pub struct RejectedSource {
    pub url: String,
    pub reason: RejectReason,
    pub stage: RejectStage,
}

impl RejectedSource {
    pub fn new(url: impl Into<String>, reason: RejectReason, stage: RejectStage) -> Self {
        Self {
            url: url.into(),
            reason,
            stage,
        }
    }
}

/// Engine labels whose `/search` path is a results page. Matched on label boundaries, so
/// `task.evil.com` and `flask.palletsprojects.com` are not "ask." engines.
const SEARCH_ENGINE_LABELS: &[&str] = &[
    "google",
    "bing",
    "duckduckgo",
    "yahoo",
    "baidu",
    "yandex",
    "ecosia",
    "startpage",
    "brave",
    "ask",
    "aol",
    "mojeek",
];

const SERP_QUERY_PARAMS: &[&str] = &["q", "p", "query", "search_query"];

/// A bare homepage or a results page is not a source. `include_domains` roots are exempt: if the
/// caller scoped research to one domain, that domain's root is an intentional target.
pub fn classify_url_shape(url: &str, include_domains: &[String]) -> Result<(), RejectReason> {
    let Ok(parsed) = url::Url::parse(url) else {
        // An unparseable URL cannot be a useful source; the reference files it under `homepage`.
        return Err(RejectReason::Homepage);
    };
    let host = parsed
        .host_str()
        .unwrap_or_default()
        .trim_start_matches("www.")
        .to_lowercase();
    let path = parsed.path().trim_end_matches('/');
    let has_query = parsed.query().is_some_and(|q| !q.is_empty());
    let lower_path = path.to_lowercase();

    if lower_path.contains("/blogsearch") || lower_path.contains("/blog-search") {
        return Err(RejectReason::Serp);
    }

    let labels: Vec<&str> = host.split('.').collect();
    if labels
        .iter()
        .any(|label| SEARCH_ENGINE_LABELS.contains(label))
    {
        let is_search_path = lower_path == "/search" || lower_path.starts_with("/search/");
        let has_search_param = parsed
            .query_pairs()
            .any(|(k, _)| SERP_QUERY_PARAMS.contains(&k.as_ref()));
        if is_search_path || has_search_param {
            return Err(RejectReason::Serp);
        }
    }

    // LinkedIn is policy-junk for synthesis on every path — profile, pulse article, promo post.
    if labels.contains(&"linkedin") && !is_exempt(&host, include_domains) {
        return Err(RejectReason::SocialPromo);
    }

    let is_bare_root = path.is_empty() && !has_query;
    if is_bare_root && !is_exempt(&host, include_domains) {
        return Err(RejectReason::Homepage);
    }

    Ok(())
}

fn is_exempt(host: &str, include_domains: &[String]) -> bool {
    include_domains.iter().any(|domain| {
        let normalized = domain
            .trim_end_matches('/')
            .to_lowercase()
            .trim_start_matches("www.")
            .to_string();
        host == normalized || host.ends_with(&format!(".{normalized}"))
    })
}

/// Whether the reranker scored this candidate as off-topic.
///
/// **A no-op in this build, and in the reference without a reranker.** The floor rejects
/// `score < 0`, which only a cross-encoder's logits reach; a rank-derived or engine-derived score
/// is never negative. `within_breadth_keep` disables the reject inside the top-N window as well,
/// because the cross-encoder's absolute logits are miscalibrated per query — on a niche query it
/// damps the whole pool below zero, canonical pages included, and a fixed cutoff collapses
/// standard depth to one source. Rank is the quality bar inside the window.
pub fn classify_score_floor(score: f64, within_breadth_keep: bool) -> Result<(), RejectReason> {
    if !score.is_finite() {
        return Ok(());
    }
    if within_breadth_keep {
        return Ok(());
    }
    if score < 0.0 {
        return Err(RejectReason::NegativeScore);
    }
    Ok(())
}

/// The question's distinct content terms, stop-word-stripped. The content gate measures overlap
/// against these.
pub fn query_content_terms(question: &str) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for word in tokenize(question) {
        if word.len() < 2 || CONTENT_STOPWORDS.contains(&word.as_str()) {
            continue;
        }
        if !seen.contains(&word) {
            seen.push(word);
        }
    }
    seen
}

/// Gate a page's text. Rejects only when it is thin **and** off-topic; fails open with no terms.
pub fn gate_content(markdown: &str, query_terms: &[String]) -> Result<(), RejectReason> {
    let words = tokenize(markdown);
    if words.len() >= WORD_FLOOR {
        return Ok(());
    }
    if query_terms.is_empty() {
        return Ok(());
    }
    let present = query_terms
        .iter()
        .filter(|term| words.contains(term))
        .count();
    let overlap = present as f64 / query_terms.len() as f64;
    if overlap >= OVERLAP_FLOOR {
        return Ok(());
    }
    if words.len() <= NEAR_EMPTY_WORDS {
        Err(RejectReason::LowContent)
    } else {
        Err(RejectReason::LowOverlap)
    }
}

fn tokenize(text: &str) -> Vec<String> {
    text.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

const CONTENT_STOPWORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "but", "for", "nor", "of", "to", "in", "on", "at", "by", "with",
    "from", "as", "is", "are", "was", "were", "be", "been", "being", "that", "this", "these",
    "those", "it", "its", "into", "than", "then", "between", "vs", "versus", "about", "over",
    "under", "how", "what", "why", "when", "which", "who", "do", "does", "using", "use",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(url: &str) -> Option<RejectReason> {
        classify_url_shape(url, &[]).err()
    }

    #[test]
    fn a_bare_root_is_a_homepage() {
        assert_eq!(reason("https://example.com"), Some(RejectReason::Homepage));
        assert_eq!(reason("https://example.com/"), Some(RejectReason::Homepage));
        assert_eq!(reason("https://example.com/article"), None);
        assert_eq!(reason("https://example.com/?x=1"), None);
    }

    #[test]
    fn an_engine_results_page_is_a_serp() {
        assert_eq!(
            reason("https://www.google.com/search?q=rust"),
            Some(RejectReason::Serp)
        );
        assert_eq!(
            reason("https://duckduckgo.com/?q=rust"),
            Some(RejectReason::Serp)
        );
        assert_eq!(
            reason("https://example.com/blogsearch/x"),
            Some(RejectReason::Serp)
        );
        // A label match alone is not a SERP: this is a real docs page.
        assert_eq!(reason("https://flask.palletsprojects.com/en/3.0/"), None);
        assert_eq!(reason("https://task.example.com/page"), None);
    }

    #[test]
    fn linkedin_is_rejected_on_every_path_unless_the_caller_asked_for_it() {
        assert_eq!(
            reason("https://www.linkedin.com/pulse/some-article"),
            Some(RejectReason::SocialPromo)
        );
        assert_eq!(
            classify_url_shape(
                "https://www.linkedin.com/pulse/some-article",
                &["linkedin.com".into()]
            ),
            Ok(())
        );
    }

    #[test]
    fn an_include_domain_exempts_its_own_root() {
        assert_eq!(
            classify_url_shape("https://en.wikipedia.org", &["en.wikipedia.org".into()]),
            Ok(())
        );
        assert_eq!(
            classify_url_shape("https://en.wikipedia.org", &[]),
            Err(RejectReason::Homepage)
        );
    }

    #[test]
    fn query_terms_are_distinct_and_stop_word_free() {
        let terms = query_content_terms("What is the difference between sqlite and duckdb?");
        assert!(!terms.contains(&"the".to_string()));
        assert!(!terms.contains(&"what".to_string()));
        assert!(terms.contains(&"sqlite".to_string()));
        assert!(terms.contains(&"duckdb".to_string()));
        assert_eq!(
            terms.len(),
            terms
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        );
    }

    #[test]
    fn a_long_page_survives_even_when_off_topic() {
        let text = "garden furniture ".repeat(60);
        assert_eq!(gate_content(&text, &["sqlite".to_string()]), Ok(()));
    }

    #[test]
    fn a_short_on_topic_page_survives() {
        assert_eq!(
            gate_content(
                "SQLite is a database that stores its data in one file.",
                &["sqlite".to_string()]
            ),
            Ok(())
        );
    }

    #[test]
    fn a_short_off_topic_page_is_low_overlap() {
        let text = "garden furniture and patio heaters for sale this summer season please buy now";
        assert_eq!(
            gate_content(text, &["sqlite".to_string()]),
            Err(RejectReason::LowOverlap)
        );
    }

    #[test]
    fn an_empty_shell_is_low_content_which_is_a_different_complaint() {
        assert_eq!(
            gate_content("Loading…", &["sqlite".to_string()]),
            Err(RejectReason::LowContent)
        );
    }

    #[test]
    fn no_query_terms_fails_open() {
        assert_eq!(gate_content("anything", &[]), Ok(()));
    }

    #[test]
    fn the_score_floor_never_fires_on_a_rank_derived_score() {
        // Which is the point: without a cross-encoder there are no negative logits, and the
        // reference's keyless path behaves the same way.
        assert_eq!(classify_score_floor(0.0164, false), Ok(()));
        assert_eq!(classify_score_floor(0.0, false), Ok(()));
        assert_eq!(
            classify_score_floor(-11.45, false),
            Err(RejectReason::NegativeScore)
        );
        // Inside the breadth window even a negative score is kept.
        assert_eq!(classify_score_floor(-11.45, true), Ok(()));
    }

    #[test]
    fn reasons_and_stages_are_the_strings_the_wire_uses() {
        assert_eq!(RejectReason::SocialPromo.as_str(), "social-promo");
        assert_eq!(RejectStage::ContentGate.as_str(), "content-gate");
    }
}
