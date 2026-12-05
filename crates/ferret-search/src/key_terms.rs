//! Key terms, for turning a concept into a query a cache index can answer.
//!
//! Ported from the reference's `key-terms.ts`. The priorities are its: title words first,
//! then headings, then bold text, then the opening paragraph — capped at 20 terms. The
//! ranking matters because a FTS5 query is an OR of these terms, and a long tail of weak
//! ones is what turns "find pages about X" into "find pages containing any word from
//! paragraph three".

use crate::patterns::Regex;

const MAX_TERMS: usize = 20;
const FIRST_PARAGRAPH_MAX_CHARS: usize = 200;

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

/// Words worth searching for, in priority order, de-duplicated, capped.
pub fn extract_key_terms(content: &str, title: &str) -> Vec<String> {
    if content.trim().is_empty() && title.trim().is_empty() {
        return Vec::new();
    }
    let mut all: Vec<String> = Vec::new();
    all.extend(tokenize(title));
    all.extend(tokenize(&headings(content).join(" ")));
    all.extend(tokenize(&bold_text(content).join(" ")));
    all.extend(tokenize(&first_paragraph(content)));

    let mut out: Vec<String> = Vec::new();
    for word in all {
        if word.chars().count() > 1 && !is_stopword(&word) && !out.contains(&word) {
            out.push(word);
            if out.len() >= MAX_TERMS {
                break;
            }
        }
    }
    out
}

/// A concept on its own: the same tokenisation, without a document to read.
pub fn concept_terms(concept: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in tokenize(concept) {
        if !is_stopword(&word) && !out.contains(&word) {
            out.push(word);
            if out.len() >= MAX_TERMS {
                break;
            }
        }
    }
    out
}

fn is_stopword(word: &str) -> bool {
    STOPWORDS.contains(&word)
}

/// The FTS5 expression for a term list: OR-ed, with quoting characters removed.
///
/// An empty list yields an empty expression, which the caller must read as "no query"
/// rather than as "match everything".
pub fn fts_query(terms: &[String]) -> String {
    terms
        .iter()
        .map(|t| t.replace(['\'', '"', '(', ')'], ""))
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn tokenize(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut cleaned = text.to_string();
    // URLs, fenced code, inline code, heading markers and emphasis markers are not words.
    for pattern in [
        r"https?://[^\s)]+",
        r"```[\s\S]*?```",
        r"`[^`]+`",
        r"(?m)^#{1,6}\s+",
        r"\*{1,3}|_{1,3}",
    ] {
        cleaned = Regex::new(pattern).replace_all(&cleaned, "");
    }
    cleaned
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|w| w.len() > 1 && w.chars().any(|c| c.is_ascii_alphabetic()))
        .map(str::to_string)
        .collect()
}

fn headings(content: &str) -> Vec<String> {
    Regex::new(r"(?m)^#{1,3}\s+(.+)$")
        .captures_all(content)
        .into_iter()
        .map(|line| line.trim_start_matches('#').trim().to_string())
        .collect()
}

fn bold_text(content: &str) -> Vec<String> {
    Regex::new(r"\*\*(.+?)\*\*").captures_all(content)
}

fn first_paragraph(content: &str) -> String {
    let mut collected: Vec<&str> = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("```") {
            continue;
        }
        collected.push(trimmed);
        break;
    }
    let joined = collected.join(" ");
    joined.chars().take(FIRST_PARAGRAPH_MAX_CHARS).collect()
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
        assert!(!terms.iter().any(|t| t == "rust"), "{terms:?}");
        assert!(terms.contains(&"heading".to_string()));
        assert!(terms.contains(&"real".to_string()));
    }

    #[test]
    fn a_url_contributes_nothing() {
        let terms = extract_key_terms("see https://example.com/a/b for more", "Title");
        assert!(!terms.iter().any(|t| t == "example" || t == "com"));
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
    }

    #[test]
    fn an_empty_input_has_no_terms() {
        assert!(extract_key_terms("", "").is_empty());
        assert!(concept_terms("   ").is_empty());
    }
}
