//! One call, several dispatches.
//!
//! Two things live here and they answer one question — *what do we actually ask the engines?*
//!
//! 1. **A query list.** The tool surface accepts a string or an array. An array means "hedge these
//!    phrasings at once": every engine is asked every query and the ranked lists are fused.
//! 2. **Variants of one query.** A single-query call may add up to two extra dispatches, because
//!    engines respond to shapes a person would not type: the bare form of an atomic error token,
//!    and a compound term quoted so an engine stops stripping its hyphen.
//!
//! Both are bounded on purpose. A variant is a second request to every engine in the pool, so the
//! budget is the design rather than an optimisation.

use std::collections::HashSet;
use std::sync::OnceLock;

use ferret_core::Vertical;

use crate::intent::extract_error_tokens;
use crate::patterns::Pattern;

/// Compound shapes: hyphenated, `snake_case`, or a word with a digit suffix.
///
/// Recognised by shape alone, with no lexicon. All three are high-IDF by construction, which is why
/// quoting one is worth a dispatch and quoting an ordinary word is not.
const HYPHENATED: &str = r"^[a-z0-9]+(?:-[a-z0-9]+)+$";
const UNDERSCORED: &str = r"^[a-z0-9]+(?:_[a-z0-9]+)+$";
/// `vec0`, `fts5`; not `v18`, whose letter prefix is a single character.
const DIGIT_SUFFIX: &str = r"^[a-z]{2,}\d+$";

/// A pathological input must not drive a long quoting loop.
const MAX_COMPOUNDS: usize = 16;

struct Shapes {
    hyphenated: Pattern,
    underscored: Pattern,
    digit_suffix: Pattern,
}

fn shapes() -> &'static Shapes {
    static SHAPES: OnceLock<Shapes> = OnceLock::new();
    SHAPES.get_or_init(|| Shapes {
        hyphenated: Pattern::insensitive(HYPHENATED),
        underscored: Pattern::insensitive(UNDERSCORED),
        digit_suffix: Pattern::insensitive(DIGIT_SUFFIX),
    })
}

/// Normalise a caller's query list.
///
/// Trims each entry, drops empty ones, and de-duplicates on a case- and whitespace-insensitive key
/// while keeping the first spelling: a caller who sends `["Rust async", "rust  async"]` asked one
/// question and should pay for one.
pub fn normalize_queries(queries: &[String]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for raw in queries {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if seen.insert(key) {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// The display form of a query list: what the response echoes back.
pub fn display_query(queries: &[String]) -> String {
    queries.join(" | ")
}

/// At most two variants of a single query, in the order they are appended.
///
/// An image query gets none: its results are a different shape, and a quoted compound is not how
/// anybody searches for a picture.
pub fn auto_variants(query: &str, vertical: Vertical) -> Vec<String> {
    if vertical == Vertical::Images {
        return Vec::new();
    }
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();

    // The bare error token. Engines answer `ERR_MODULE_NOT_FOUND` with the fix, and the whole
    // sentence with blog posts about something else.
    let tokens = extract_error_tokens(trimmed);
    if !tokens.is_empty() {
        push_if_new(&mut out, trimmed, &tokens.join(" "));
        // The rare-term variant is suppressed when this one fires: the bare token is the recall
        // lever that works for an error, and quoting a compound inside the sentence anchors the
        // wrong words.
        return out;
    }

    // The quoted compound term. Engines drop the hyphen and search the dominant word
    // (`sqlite-vec` becomes `sqlite`), so quoting it is what asks for the exact token.
    if let Some(variant) = rare_term_variant(trimmed) {
        push_if_new(&mut out, trimmed, &variant);
    }
    out
}

fn push_if_new(out: &mut Vec<String>, original: &str, variant: &str) {
    let same = variant.trim().eq_ignore_ascii_case(original.trim());
    let duplicate = out
        .iter()
        .any(|existing| existing.trim().eq_ignore_ascii_case(variant.trim()));
    if !same && !duplicate {
        out.push(variant.to_string());
    }
}

/// Quote the query's compound tokens, first occurrence each.
pub fn rare_term_variant(query: &str) -> Option<String> {
    let compounds = compound_tokens(query);
    if compounds.is_empty() {
        return None;
    }
    let mut out = query.to_string();
    for token in compounds {
        if let Some(quoted) = quote_first_occurrence(&out, &token) {
            out = quoted;
        }
    }
    (out != query).then_some(out)
}

/// The distinct compound tokens in a query, lowercased and capped.
pub fn compound_tokens(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in query.split_whitespace() {
        if let Some(token) = classify_compound(raw)
            && !out.contains(&token)
        {
            out.push(token);
            if out.len() >= MAX_COMPOUNDS {
                break;
            }
        }
    }
    out
}

fn classify_compound(raw: &str) -> Option<String> {
    let trimmed = raw.trim_matches(|c: char| !c.is_alphanumeric());
    let token = trimmed.to_lowercase();
    if token.chars().count() < 3 {
        return None;
    }
    // A date like 2026-06-12 is excluded: there has to be a letter.
    if !token.chars().any(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let shapes = shapes();
    (shapes.hyphenated.is_match(&token)
        || shapes.underscored.is_match(&token)
        || shapes.digit_suffix.is_match(&token))
    .then_some(token)
}

/// Wrap the first whole-word occurrence of `token` in quotes.
///
/// The words are found by walking the query's whitespace-separated runs, so each candidate has a
/// byte range in the *original* string. The previous version lowercased the whole query and used
/// offsets from the lowercased copy to slice the original — correct only while lowercasing preserves
/// byte length, which it does not (`İ` becomes three bytes). Comparing word by word removes the
/// translation entirely.
///
/// Requiring a whole whitespace-separated word is what makes an already-quoted token (`"sqlite-vec"`)
/// a no-op instead of a double quote.
fn quote_first_occurrence(query: &str, token: &str) -> Option<String> {
    for (start, end) in words(query) {
        if !query[start..end].to_lowercase().eq(token) {
            continue;
        }
        let mut out = String::with_capacity(query.len() + 2);
        out.push_str(&query[..start]);
        out.push('"');
        out.push_str(&query[start..end]);
        out.push('"');
        out.push_str(&query[end..]);
        return Some(out);
    }
    None
}

/// Byte ranges of the runs between whitespace.
fn words(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (at, ch) in text.char_indices() {
        match (ch.is_whitespace(), start) {
            (false, None) => start = Some(at),
            (true, Some(from)) => {
                out.push((from, at));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        out.push((from, text.len()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn a_query_list_is_trimmed_and_deduplicated() {
        let out = normalize_queries(&list(&["  Rust async ", "rust  async", "RUST ASYNC", ""]));
        assert_eq!(out, vec!["Rust async"]);
    }

    #[test]
    fn different_queries_survive_in_order() {
        let out = normalize_queries(&list(&["sqlite wal", "postgres replication"]));
        assert_eq!(out, vec!["sqlite wal", "postgres replication"]);
    }

    #[test]
    fn the_display_form_is_joined() {
        assert_eq!(display_query(&list(&["a", "b"])), "a | b");
    }

    #[test]
    fn an_error_query_gets_the_bare_token_and_nothing_else() {
        let variants = auto_variants("fix ERR_MODULE_NOT_FOUND when importing", Vertical::Code);
        assert_eq!(variants, vec!["ERR_MODULE_NOT_FOUND"]);
    }

    #[test]
    fn a_compound_query_gets_one_quoted_variant() {
        let variants = auto_variants("sqlite-vec index size", Vertical::General);
        assert_eq!(variants, vec!["\"sqlite-vec\" index size"]);
    }

    #[test]
    fn an_ordinary_query_gets_no_variant() {
        assert!(auto_variants("rust async runtime", Vertical::General).is_empty());
        assert!(auto_variants("postgres logical replication", Vertical::General).is_empty());
    }

    #[test]
    fn the_variant_is_never_a_copy_of_the_original() {
        // Already quoted: quoting again would be a no-op dispatch.
        assert!(rare_term_variant("\"sqlite-vec\" size").is_none());
    }

    #[test]
    fn images_get_no_variants() {
        assert!(auto_variants("sqlite-vec", Vertical::Images).is_empty());
    }

    #[test]
    fn compound_shapes_are_recognised_without_a_lexicon() {
        assert_eq!(
            compound_tokens("sqlite-vec rrf_k fts5"),
            vec!["sqlite-vec", "rrf_k", "fts5"]
        );
        // Not compounds: an ordinary word, a date, a short digit suffix.
        assert!(compound_tokens("rust 2026-06-12 v18").is_empty());
        assert!(
            compound_tokens("e2e").is_empty(),
            "one letter then digits is an abbreviation"
        );
    }

    #[test]
    fn quoting_respects_word_boundaries() {
        // `fts5` must not be quoted inside a longer word.
        assert!(rare_term_variant("xfts5x").is_none());
        assert_eq!(
            rare_term_variant("use fts5 here").unwrap(),
            "use \"fts5\" here"
        );
    }

    #[test]
    fn a_compound_token_keeps_its_original_case_when_quoted() {
        assert_eq!(
            rare_term_variant("check FTS5 support").unwrap(),
            "check \"FTS5\" support"
        );
    }

    #[test]
    fn a_case_mapping_that_changes_length_still_quotes_the_right_word() {
        // `İ`.to_lowercase() is three bytes: offsets from the lowercased copy do not address the
        // original, which is why the words are located in the original instead.
        let quoted = rare_term_variant("İstanbul fts5").unwrap();
        assert_eq!(quoted, "İstanbul \"fts5\"");
    }
}
