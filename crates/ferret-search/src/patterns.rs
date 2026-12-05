//! Case-insensitive regular expressions, compiled once per pattern.
//!
//! The reference's router is written as JavaScript regex literals with the `i` flag. A
//! hand-rolled matcher over the same rules would drift from them the first time one
//! needed a word boundary, so this wraps the `regex` crate and applies the flag.
//!
//! Compilation is cached by pattern text. The router evaluates a dozen patterns per
//! query, which is not a hot path, but recompiling them per call is the kind of waste
//! that shows up later as a mystery profile.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub struct Regex {
    inner: regex::Regex,
}

impl Regex {
    /// Compile `pattern` case-insensitively, or reuse the cached compilation.
    ///
    /// Case-insensitive is the default because that is the reference's default: its
    /// intent words are `/…/i`. The token families are **not** — `HTTPS` is a code token
    /// and `https` is an ordinary word, and a token regex that ignored case would call
    /// every five-letter word an acronym. Those use [`Regex::sensitive`].
    pub fn new(pattern: &str) -> Self {
        Self::build(pattern, true)
    }

    /// Compile `pattern` case-sensitively.
    pub fn sensitive(pattern: &str) -> Self {
        Self::build(pattern, false)
    }

    fn build(pattern: &str, case_insensitive: bool) -> Self {
        static CACHE: OnceLock<Mutex<HashMap<(String, bool), regex::Regex>>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let mut guard = cache.lock().unwrap_or_else(|p| p.into_inner());
        let compiled = guard
            .entry((pattern.to_string(), case_insensitive))
            .or_insert_with(|| {
                regex::RegexBuilder::new(pattern)
                    .case_insensitive(case_insensitive)
                    .build()
                    .unwrap_or_else(|e| panic!("pattern {pattern:?} does not compile: {e}"))
            });
        Self {
            inner: compiled.clone(),
        }
    }

    pub fn search<'h>(&self, haystack: &'h str) -> Option<&'h str> {
        self.inner.find(haystack).map(|m| m.as_str())
    }

    pub fn is_match_ci(&self, haystack: &str) -> bool {
        self.inner.is_match(haystack)
    }

    /// Capture groups 1 and 2 of the first match, when both participate.
    pub fn capture(&self, haystack: &str) -> Option<Captures> {
        let caps = self.inner.captures(haystack)?;
        let first = caps.get(1).map(|m| m.as_str().to_string());
        let second = caps.get(2).map(|m| m.as_str().to_string());
        // A pattern with no groups is not a capture.
        if first.is_none() && second.is_none() {
            return None;
        }
        Some(Captures { first, second })
    }

    /// Replace every match with `replacement`.
    pub fn replace_all(&self, haystack: &str, replacement: &str) -> String {
        self.inner.replace_all(haystack, replacement).into_owned()
    }

    /// Every full match, in order.
    pub fn captures_all(&self, haystack: &str) -> Vec<String> {
        self.inner
            .find_iter(haystack)
            .map(|m| m.as_str().to_string())
            .collect()
    }
}

pub struct Captures {
    first: Option<String>,
    second: Option<String>,
}

impl Captures {
    pub fn get(&self, index: usize) -> Option<&str> {
        match index {
            1 => self.first.as_deref(),
            2 => self.second.as_deref(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_is_case_insensitive() {
        let re = Regex::new(r"\b(latest|news)\b");
        assert!(re.search("LATEST news").is_some());
        assert!(re.is_match_ci("Latest"));
    }

    #[test]
    fn word_boundaries_hold() {
        let re = Regex::new(r"\bnews\b");
        assert!(re.search("the news today").is_some());
        assert!(
            re.search("newspaper").is_none(),
            "a boundary is what keeps `news` out of `newspaper`"
        );
    }

    #[test]
    fn captures_are_numbered_from_one() {
        let re = Regex::new(r"(\d{4})\s+to\s+(\d{4})");
        let caps = re.capture("from 2019 to 2021").unwrap();
        assert_eq!(caps.get(1), Some("2019"));
        assert_eq!(caps.get(2), Some("2021"));
    }

    #[test]
    fn a_pattern_without_groups_yields_no_capture() {
        assert!(Regex::new(r"\d+").capture("123").is_none());
    }

    #[test]
    fn a_case_sensitive_pattern_ignores_lowercase() {
        let sensitive = Regex::sensitive(r"\b[A-Z][A-Z0-9_]{4,}\b");
        assert_eq!(sensitive.captures_all("HTTPS setup"), vec!["HTTPS"]);
        let insensitive = Regex::new(r"\b[A-Z][A-Z0-9_]{4,}\b");
        assert_eq!(insensitive.captures_all("HTTPS setup").len(), 2);
    }

    #[test]
    fn all_matches_come_back_in_order() {
        let re = Regex::sensitive(r"\b[A-Z][A-Z0-9_]{4,}\b");
        assert_eq!(
            re.captures_all("ERR_ONE then HTTPS then TWO"),
            vec!["ERR_ONE", "HTTPS"]
        );
    }
}
