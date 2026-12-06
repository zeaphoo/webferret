//! Key terms: turning a document or a concept into a query a cache index can answer.
//!
//! `docs/spec/key-terms.md` is the written form. The rules are simple and the risk is all in the tail: a
//! full-text query is an OR of these terms, so a long tail of weak ones turns "find pages about X"
//! into "find pages containing any word from paragraph three". Hence the source priority and the
//! cap, rather than a flat bag of words.

use std::collections::HashSet;
use std::sync::OnceLock;

use crate::patterns::Pattern;

const MAX_TERMS: usize = 20;
const FIRST_PARAGRAPH_MAX_CHARS: usize = 200;

/// Markup that is removed before splitting.
///
/// Order matters: a fenced block is removed before inline code, so a fence's own backticks cannot be
/// left behind as an empty-code span boundary.
const STRIP: &[&str] = &[
    r"https?://[^\s)]+",
    r"```[\s\S]*?```",
    r"`[^`]+`",
    r"(?m)^#{1,6}\s+",
    r"\*{1,3}|_{1,3}",
];

/// The heading levels a document's terms are drawn from.
const HEADING: &str = r"(?m)^#{1,3}\s+(.+)$";
/// A bold phrase, markers included; they are trimmed off the match.
const BOLD: &str = r"\*\*(.+?)\*\*";

/// A curated English stopword set. Data, not logic: it is kept as a fixed table.
const STOPWORDS: &[&str] = &[
    "a",
    "an",
    "the",
    "and",
    "or",
    "but",
    "in",
    "on",
    "at",
    "to",
    "for",
    "of",
    "with",
    "by",
    "from",
    "is",
    "it",
    "as",
    "be",
    "was",
    "were",
    "been",
    "are",
    "am",
    "has",
    "have",
    "had",
    "do",
    "does",
    "did",
    "will",
    "would",
    "could",
    "should",
    "may",
    "might",
    "can",
    "shall",
    "not",
    "no",
    "nor",
    "so",
    "yet",
    "both",
    "each",
    "few",
    "more",
    "most",
    "other",
    "some",
    "such",
    "than",
    "too",
    "very",
    "just",
    "about",
    "above",
    "after",
    "again",
    "all",
    "also",
    "any",
    "because",
    "before",
    "below",
    "between",
    "during",
    "further",
    "here",
    "how",
    "into",
    "its",
    "itself",
    "me",
    "my",
    "myself",
    "once",
    "only",
    "our",
    "ours",
    "ourselves",
    "out",
    "over",
    "own",
    "same",
    "she",
    "he",
    "her",
    "him",
    "his",
    "hers",
    "that",
    "their",
    "theirs",
    "them",
    "themselves",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "through",
    "under",
    "until",
    "up",
    "we",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "whom",
    "why",
    "you",
    "your",
    "yours",
    "yourself",
    "i",
    "if",
];

fn strip_patterns() -> &'static Vec<Pattern> {
    static PATTERNS: OnceLock<Vec<Pattern>> = OnceLock::new();
    PATTERNS.get_or_init(|| STRIP.iter().map(|p| Pattern::insensitive(p)).collect())
}

fn heading_pattern() -> &'static Pattern {
    static PATTERN: OnceLock<Pattern> = OnceLock::new();
    PATTERN.get_or_init(|| Pattern::insensitive(HEADING))
}

fn bold_pattern() -> &'static Pattern {
    static PATTERN: OnceLock<Pattern> = OnceLock::new();
    PATTERN.get_or_init(|| Pattern::insensitive(BOLD))
}

fn stopwords() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| STOPWORDS.iter().copied().collect())
}

/// Words worth searching for, in priority order, de-duplicated, capped.
pub fn extract_key_terms(content: &str, title: &str) -> Vec<String> {
    if content.trim().is_empty() && title.trim().is_empty() {
        return Vec::new();
    }
    let sources = [
        title.to_string(),
        headings(content).join(" "),
        bold_text(content).join(" "),
        first_paragraph(content),
    ];
    collect(sources.iter().flat_map(|source| tokenize(source)))
}

/// A concept on its own: the same tokenisation, without a document to read.
pub fn concept_terms(concept: &str) -> Vec<String> {
    collect(
        tokenize(concept)
            .into_iter()
            .filter(|word| word.chars().count() > 1),
    )
}

/// Take words in priority order until the cap, skipping stopwords, repeats and one-character
/// tokens.
fn collect(words: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for word in words {
        if word.chars().count() <= 1
            || stopwords().contains(word.as_str())
            || !seen.insert(word.clone())
        {
            continue;
        }
        out.push(word);
        if out.len() >= MAX_TERMS {
            break;
        }
    }
    out
}

/// The FTS5 expression for a term list: OR-ed, with quoting characters removed.
///
/// An empty list yields an empty expression, which the caller must read as "no query" rather than
/// as "match everything".
pub fn fts_query(terms: &[String]) -> String {
    terms
        .iter()
        .map(|term| term.replace(['\'', '"', '(', ')'], ""))
        .filter(|term| !term.is_empty())
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn tokenize(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut cleaned = text.to_string();
    for pattern in strip_patterns() {
        cleaned = pattern.replace_all(&cleaned, "");
    }
    cleaned
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|word| word.len() > 1 && word.chars().any(|c| c.is_ascii_alphabetic()))
        .map(str::to_string)
        .collect()
}

fn headings(content: &str) -> Vec<String> {
    heading_pattern()
        .all(content)
        .into_iter()
        .map(|line| line.trim_start_matches('#').trim().to_string())
        .collect()
}

fn bold_text(content: &str) -> Vec<String> {
    bold_pattern()
        .all(content)
        .into_iter()
        .map(|phrase| phrase.trim_matches('*').to_string())
        .collect()
}

/// The first line that is prose: not empty, not a heading, not a fence.
fn first_paragraph(content: &str) -> String {
    let line = content
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with("```"))
        .unwrap_or_default();
    line.chars().take(FIRST_PARAGRAPH_MAX_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_comes_first() {
        let terms = extract_key_terms("body words here", "Tokio runtime");
        assert_eq!(terms[0], "tokio");
        assert_eq!(terms[1], "runtime");
    }

    #[test]
    fn stopwords_are_not_terms() {
        let terms = concept_terms("how to use the tokio runtime");
        assert!(!terms.contains(&"how".to_string()));
        assert!(!terms.contains(&"the".to_string()));
        assert!(terms.contains(&"tokio".to_string()));
    }

    #[test]
    fn markup_is_not_words() {
        let terms = extract_key_terms(
            "```rust\nlet x = 1;\n```\nThe **real** content",
            "# Heading",
        );
        assert!(!terms.iter().any(|term| term == "rust"), "{terms:?}");
        assert!(terms.contains(&"heading".to_string()));
        assert!(terms.contains(&"real".to_string()));
    }

    #[test]
    fn a_url_contributes_nothing() {
        let terms = extract_key_terms("see https://example.com/a/b for more", "Title");
        assert!(!terms.iter().any(|term| term == "example" || term == "com"));
    }

    #[test]
    fn terms_are_capped_and_deduplicated() {
        let long: String = (0..60).map(|i| format!("term{i} ")).collect();
        let terms = extract_key_terms(&long, "x");
        assert!(terms.len() <= MAX_TERMS);
        let mut unique = terms.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), terms.len());
    }

    #[test]
    fn the_fts_expression_is_an_or_of_clean_terms() {
        assert_eq!(
            fts_query(&["a(b".to_string(), "c\"d".to_string()]),
            "ab OR cd"
        );
        assert_eq!(fts_query(&[]), "", "an empty term list is no query at all");
        assert_eq!(
            fts_query(&["()".to_string()]),
            "",
            "and a term of syntax alone is no term"
        );
    }

    #[test]
    fn an_empty_input_has_no_terms() {
        assert!(extract_key_terms("", "").is_empty());
        assert!(concept_terms("   ").is_empty());
    }

    #[test]
    fn the_opening_paragraph_is_capped() {
        let long = "word ".repeat(200);
        let terms = extract_key_terms(&long, "");
        assert!(terms.len() <= MAX_TERMS);
        // The paragraph is cut before tokenising, so a word straddling the cut is cut with it.
        let straddling = format!("{}x tail", "a".repeat(FIRST_PARAGRAPH_MAX_CHARS));
        assert!(
            !extract_key_terms(&straddling, "")
                .iter()
                .any(|t| t == "tail"),
            "the cut is at the character count, not at the next word boundary"
        );
    }

    #[test]
    fn a_hyphenated_term_survives_as_one_word() {
        let terms = concept_terms("sqlite-vec index");
        assert!(terms.contains(&"sqlite-vec".to_string()), "{terms:?}");
    }
}
