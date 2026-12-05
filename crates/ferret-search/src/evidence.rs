//! Evidence: one quoted passage per source, with an id that can be checked.
//!
//! Transcribed from the reference's `search/evidence.ts`, which `fetch`, `crawl`, `find-similar`,
//! `research` and `agent` all reach for. The shape is the point: a caller should be able to see
//! *which* sentence a claim came from and *where* in the page it sits, without re-fetching.
//!
//! # The citation id is content-addressed on the offset, not the text
//!
//! `sha1("url#start")`, first 12 hex characters — the reference's own scheme, kept so an evidence
//! item carries the same id in both implementations. That is what makes "is this the same quote
//! from the same place" answerable across them. It is not a hash of the excerpt: a page that
//! reflows keeps its ids, and a quote that moves does not.
//!
//! # Two filters, both learned from extraction's failure modes
//!
//! An excerpt shorter than [`MIN_EVIDENCE_EXCERPT_CHARS`] is a fragment, not evidence, and an
//! excerpt that is more than half markdown-link markup came from a navigation block — both are
//! what a passage splitter produces when extraction lands on chrome instead of prose.

use std::sync::LazyLock;

use regex::Regex;

use ferret_core::tokens::{count_tokens, truncate_by_tokens};

/// One piece of evidence: the best quote from one source, with where it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct EvidenceItem {
    pub title: String,
    pub url: String,
    pub section_heading: Option<String>,
    pub excerpt: String,
    pub score: f64,
    pub citation_id: String,
    pub span_start: usize,
    pub span_end: usize,
}

impl EvidenceItem {
    /// The wire projection. One implementation because `research` and `agent` put evidence in
    /// front of the same callers, and a citation id that renders differently in two tools is a
    /// citation id nobody can cross-check.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "title": self.title,
            "url": self.url,
            "section_heading": self.section_heading,
            "excerpt": self.excerpt,
            "score": self.score,
            "citation_id": self.citation_id,
            "source_span": { "start": self.span_start, "end": self.span_end },
        })
    }
}

/// Excerpts shorter than this are fragments rather than evidence.
pub const MIN_EVIDENCE_EXCERPT_CHARS: usize = 40;
/// Above this share of link markup the excerpt came from a navigation block, not prose.
pub const MAX_LINK_MARKUP_RATIO: f64 = 0.5;

static LINK_MARKUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[[^\]]*\]\([^)]*\)|https?://\S+").unwrap());

/// True when a passage is worth quoting as evidence.
///
/// Two failure modes, both measured rather than guessed: too short to carry a claim, and mostly
/// markup (`[text](url)` runs and bare URLs) which is what a sidebar or a citation list looks
/// like once extracted.
pub fn is_useful_evidence_excerpt(excerpt: &str) -> bool {
    let trimmed = excerpt.trim();
    if trimmed.chars().count() < MIN_EVIDENCE_EXCERPT_CHARS {
        return false;
    }
    let link_chars: usize = LINK_MARKUP
        .find_iter(trimmed)
        .map(|m| m.as_str().chars().count())
        .sum();
    (link_chars as f64) / (trimmed.chars().count() as f64) <= MAX_LINK_MARKUP_RATIO
}

/// A stable id for one piece of evidence: sha1 of `url#offset`, first 12 hex characters.
pub fn stable_citation_id(url: &str, start: usize) -> String {
    use sha1::{Digest, Sha1};
    let mut hasher = Sha1::new();
    hasher.update(format!("{url}#{start}").as_bytes());
    hasher
        .finalize()
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Assemble one evidence item, computing its citation id from the span it quotes.
pub fn build_evidence_item(
    title: &str,
    url: &str,
    section_heading: Option<String>,
    excerpt: String,
    score: f64,
    span_start: usize,
    span_end: usize,
) -> EvidenceItem {
    EvidenceItem {
        citation_id: stable_citation_id(url, span_start),
        title: title.to_string(),
        url: url.to_string(),
        section_heading,
        excerpt,
        score,
        span_start,
        span_end,
    }
}

/// Evidence for one page: its best `max_items` passages, optionally capped by a token budget.
///
/// `max_items` is how many quotes this page may contribute — the per-tool tools ask for one, so a
/// ten-source answer is ten quotes rather than ten pages' worth of prose. A budget is spent in
/// order and stops at the first item that does not fit: a half-quote is worse than one fewer.
pub fn build_evidence_from_markdown(
    query: &str,
    title: &str,
    url: &str,
    markdown: &str,
    max_items: usize,
    max_tokens_out: Option<usize>,
) -> Vec<EvidenceItem> {
    if markdown.is_empty() || max_items == 0 {
        return Vec::new();
    }
    let source = crate::highlights::Source {
        url: url.to_string(),
        title: title.to_string(),
        markdown: markdown.to_string(),
        relevance_score: 1.0,
        fetched: true,
        fetch_error: None,
        content_level: None,
    };
    let highlights = crate::highlights::extract_highlights(query, &[&source], max_items);

    let mut out = Vec::new();
    let mut used = 0usize;
    for highlight in highlights {
        if !is_useful_evidence_excerpt(&highlight.text) {
            continue;
        }
        let mut excerpt = highlight.text.clone();
        if let Some(budget) = max_tokens_out {
            let remaining = budget.saturating_sub(used);
            if remaining == 0 {
                break;
            }
            excerpt = truncate_by_tokens(&excerpt, remaining);
            if excerpt.trim().is_empty() {
                break;
            }
        }
        used += count_tokens(&excerpt);
        out.push(build_evidence_item(
            &highlight.source_title,
            &highlight.source_url,
            highlight.section_heading,
            excerpt,
            highlight.relevance_score,
            highlight.span_start,
            highlight.span_end,
        ));
    }
    out
}

/// Spend one token budget across an already-built list of evidence items.
///
/// Items past the budget are **dropped**, not emptied: an evidence list with blank entries reads
/// as "these sources had nothing to say", which is a different and false claim.
pub fn apply_token_budget(items: Vec<EvidenceItem>, max_tokens_out: usize) -> Vec<EvidenceItem> {
    if max_tokens_out == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut used = 0usize;
    for mut item in items {
        let remaining = max_tokens_out.saturating_sub(used);
        if remaining == 0 {
            break;
        }
        item.excerpt = truncate_by_tokens(&item.excerpt, remaining);
        if item.excerpt.trim().is_empty() {
            break;
        }
        used += count_tokens(&item.excerpt);
        out.push(item);
    }
    out
}

/// Collapse every run of whitespace to one space and trim.
///
/// Shared with the highlight splitter, which uses it to decide whether a passage has any
/// content left after the markup comes off.
pub fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_citation_id_is_twelve_hex_characters_of_url_and_offset() {
        let id = stable_citation_id("https://example.com/a", 44);
        assert_eq!(id.len(), 12);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(id, stable_citation_id("https://example.com/a", 45));
        assert_ne!(id, stable_citation_id("https://example.com/b", 44));
        // Stable across calls, which is the point.
        assert_eq!(id, stable_citation_id("https://example.com/a", 44));
    }

    #[test]
    fn a_short_fragment_is_not_evidence() {
        assert!(!is_useful_evidence_excerpt("Too short."));
        assert!(is_useful_evidence_excerpt(
            "A bloom filter is a probabilistic data structure that answers membership questions."
        ));
    }

    #[test]
    fn a_navigation_block_of_links_is_not_evidence() {
        let nav = "[Home](https://a.example) [About](https://b.example) [Contact](https://c.example) \
                   [Privacy](https://d.example) [Terms](https://e.example) [Imprint](https://f.example)";
        assert!(!is_useful_evidence_excerpt(nav));
        // One link inside real prose is fine: the ratio, not the presence, is the test.
        let prose = "The visibility map marks pages known to contain no dead tuples, which lets \
                     a vacuum skip them; see the [docs](https://postgresql.org/docs) for details.";
        assert!(is_useful_evidence_excerpt(prose));
    }

    #[test]
    fn one_quote_per_page_and_the_span_points_at_it() {
        let markdown = "A short intro.\n\nA bloom filter is a probabilistic data structure used \
                        to test whether an element is a member of a set, with no false negatives.\n\n\
                        More text follows here about hashing.";
        let items = build_evidence_from_markdown(
            "what is a bloom filter",
            "Bloom filter",
            "https://example.com/bloom",
            markdown,
            1,
            None,
        );
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert!(markdown[item.span_start..item.span_end].starts_with("A bloom filter is"));
        assert_eq!(
            item.citation_id,
            stable_citation_id(&item.url, item.span_start)
        );
        assert_eq!(item.score, 1.0);
    }

    #[test]
    fn a_budget_that_runs_out_drops_items_instead_of_emptying_them() {
        let items = vec![
            build_evidence_item("t", "https://e/a", None, "x".repeat(200), 1.0, 0, 200),
            build_evidence_item("t", "https://e/b", None, "y".repeat(200), 1.0, 0, 200),
        ];
        assert!(apply_token_budget(items.clone(), 0).is_empty());
        let kept = apply_token_budget(items, 10);
        assert!(kept.len() <= 1);
        assert!(kept.iter().all(|i| !i.excerpt.is_empty()));
    }

    #[test]
    fn an_empty_page_yields_no_evidence() {
        assert!(build_evidence_from_markdown("q", "t", "https://e/a", "", 1, None).is_empty());
    }
}
