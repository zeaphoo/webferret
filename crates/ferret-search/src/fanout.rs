//! One call, several dispatches.
//!
//! Two things live here, and they share a question — "what do we actually ask the
//! engines?":
//!
//! 1. **A query list.** `query: string | string[]` is the reference's tool surface, and
//!    an array means "hedge these phrasings at once": every engine is asked every query
//!    and the ranked lists are fused.
//! 2. **Variants of one query.** For a single-query call the reference fires up to two
//!    extra dispatches concurrently, because engines respond to shapes a person would not
//!    type: the bare form of an atomic error token, and a compound term quoted so an
//!    engine stops stripping its hyphen.
//!
//! Both are bounded on purpose. A variant is a second request to every engine in the
//! pool, so the budget is the design, not an optimisation.

use crate::intent::extract_error_tokens;
use crate::patterns::Regex;

/// Normalise a caller's query list.
///
/// Trims each entry, drops empty ones, and de-duplicates by a case- and
/// whitespace-insensitive key while keeping the first spelling — a caller who sends
/// `["Rust async", "rust  async"]` asked one question and should pay for one.
pub fn normalize_queries(queries: &[String]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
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
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(trimmed.to_string());
    }
    out
}

/// The display form of a query list: what the response echoes back.
pub fn display_query(queries: &[String]) -> String {
    queries.join(" | ")
}

/// At most two variants of a single query, in the order the reference appends them.
///
/// `images` gets none: an image query's results are a different shape and a quoted
/// compound term is not how anybody searches for a picture.
pub fn auto_variants(query: &str, vertical: ferret_core::Vertical) -> Vec<String> {
    if vertical == ferret_core::Vertical::Images {
        return Vec::new();
    }
    let mut out = Vec::new();
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return out;
    }

    // The bare error token. Engines answer `ERR_MODULE_NOT_FOUND` with the fix and the
    // whole sentence with blog posts about something else.
    let tokens = extract_error_tokens(trimmed);
    if !tokens.is_empty() {
        let variant = tokens.join(" ");
        push_if_new(&mut out, trimmed, &variant);
        // The reference suppresses the rare-term variant when the error-token variant
        // fires: the bare token is the recall lever that works for an error, and quoting
        // a compound inside the sentence anchors the wrong words.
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
    let same = variant.trim().to_lowercase() == original.trim().to_lowercase();
    if same
        || out
            .iter()
            .any(|v| v.trim().eq_ignore_ascii_case(variant.trim()))
    {
        return;
    }
    out.push(variant.to_string());
}

/// Quote the query's compound tokens, first occurrence each.
///
/// A compound token is recognised by shape alone — no lexicon: hyphenated, `snake_case`,
/// or a word of two or more letters with a digit suffix (`vec0`, `fts5`). All three are
/// high-IDF by construction, which is why quoting them is worth a dispatch and quoting an
/// ordinary word is not.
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
    if out == query { None } else { Some(out) }
}

/// The distinct compound tokens in a query, lowercased, capped so a pathological input
/// cannot drive a regex loop.
pub fn compound_tokens(query: &str) -> Vec<String> {
    const MAX: usize = 16;
    let mut out: Vec<String> = Vec::new();
    for raw in query.split_whitespace() {
        if let Some(token) = classify_compound(raw).filter(|t| !out.contains(t)) {
            out.push(token);
            if out.len() >= MAX {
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
    // Excludes a date like 2026-06-12: there has to be a letter.
    if !token.chars().any(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let hyphenated = Regex::new(r"^[a-z0-9]+(?:-[a-z0-9]+)+$").is_match_ci(&token);
    let underscored = Regex::new(r"^[a-z0-9]+(?:_[a-z0-9]+)+$").is_match_ci(&token);
    // `vec0`, `fts5`; not `v18`, whose letter prefix is one character.
    let digit_suffix = Regex::new(r"^[a-z]{2,}\d+$").is_match_ci(&token);
    (hyphenated || underscored || digit_suffix).then_some(token)
}

fn quote_first_occurrence(query: &str, token: &str) -> Option<String> {
    let lower = query.to_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find(token) {
        let start = from + at;
        let end = start + token.len();
        // The reference's rule exactly: the token is a whole whitespace-separated word.
        // Requiring whitespace rather than "not alphanumeric" is what makes an already
        // quoted token (`"sqlite-vec"`) a no-op instead of a double quote.
        let before_ok = start == 0
            || query[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        let after_ok =
            end >= query.len() || query[end..].chars().next().is_some_and(char::is_whitespace);
        if before_ok && after_ok {
            let mut out = String::with_capacity(query.len() + 2);
            out.push_str(&query[..start]);
            out.push('"');
            out.push_str(&query[start..end]);
            out.push('"');
            out.push_str(&query[end..]);
            return Some(out);
        }
        from = end;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_core::Vertical;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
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
        assert_eq!(
            display_query(&list(&["a", "b"])),
            "a | b",
            "the reference echoes the inputs joined this way"
        );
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
}
