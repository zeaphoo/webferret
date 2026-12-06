//! Case-insensitive regular expressions, compiled once and held.
//!
//! The routing rules are written as patterns with the `i` flag, exactly as a regex is written in
//! most languages, and they stay patterns rather than hand-rolled matchers: the first rule that
//! needs a word boundary would drift otherwise.
//!
//! # Why there is no global cache
//!
//! This used to be a lazily-filled `HashMap` behind a `Mutex`, keyed by pattern text, so that a
//! `Regex::new(PATTERN)` at a call site was a lock and a hash lookup rather than a compile. The
//! cost of that design is paid on **every** match — a lock, a hash, an `Arc` clone — to avoid a
//! one-time compile. A module that owns its patterns in a `OnceLock` pays neither: the first match
//! compiles them, every later match is a deref.

/// A compiled pattern.
pub struct Pattern {
    compiled: regex::Regex,
}

impl Pattern {
    /// Case-insensitive, which is the default for word rules: `News`, `NEWS` and `news` are the same
    /// request.
    pub fn insensitive(pattern: &str) -> Self {
        Self::build(pattern, true)
    }

    /// Case-sensitive, for token families where case *is* the signal: `HTTPS` is a code token and
    /// `https` is an ordinary word, so a token rule that ignored case would call every five-letter
    /// word an acronym.
    pub fn sensitive(pattern: &str) -> Self {
        Self::build(pattern, false)
    }

    fn build(pattern: &str, case_insensitive: bool) -> Self {
        Self {
            compiled: regex::RegexBuilder::new(pattern)
                .case_insensitive(case_insensitive)
                .build()
                .unwrap_or_else(|error| panic!("pattern {pattern:?} does not compile: {error}")),
        }
    }

    pub fn is_match(&self, haystack: &str) -> bool {
        self.compiled.is_match(haystack)
    }

    /// The first match, or `None`.
    pub fn find<'h>(&self, haystack: &'h str) -> Option<&'h str> {
        self.compiled.find(haystack).map(|found| found.as_str())
    }

    /// The first match's numbered groups, when at least one participates.
    ///
    /// Two groups is the most any pattern here needs, and a pattern with none is not a capture.
    pub fn groups(&self, haystack: &str) -> Option<Groups> {
        let captures = self.compiled.captures(haystack)?;
        let groups = Groups {
            first: captures.get(1).map(|found| found.as_str().to_string()),
            second: captures.get(2).map(|found| found.as_str().to_string()),
        };
        (groups.first.is_some() || groups.second.is_some()).then_some(groups)
    }

    /// Replace every match with `replacement`.
    pub fn replace_all(&self, haystack: &str, replacement: &str) -> String {
        self.compiled
            .replace_all(haystack, replacement)
            .into_owned()
    }

    /// Every full match, in order.
    pub fn all<'h>(&self, haystack: &'h str) -> Vec<&'h str> {
        self.compiled
            .find_iter(haystack)
            .map(|found| found.as_str())
            .collect()
    }
}

/// Captured groups, 1-based, as they appeared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Groups {
    first: Option<String>,
    second: Option<String>,
}

impl Groups {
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
        let pattern = Pattern::insensitive(r"\b(latest|news)\b");
        assert!(pattern.is_match("LATEST news"));
        assert!(pattern.is_match("Latest"));
    }

    #[test]
    fn word_boundaries_hold() {
        let pattern = Pattern::insensitive(r"\bnews\b");
        assert!(pattern.is_match("the news today"));
        assert!(
            !pattern.is_match("newspaper"),
            "a boundary is what keeps `news` out of `newspaper`"
        );
    }

    #[test]
    fn captures_are_numbered_from_one() {
        let pattern = Pattern::insensitive(r"(\d{4})\s+to\s+(\d{4})");
        let groups = pattern.groups("from 2019 to 2021").unwrap();
        assert_eq!(groups.get(1), Some("2019"));
        assert_eq!(groups.get(2), Some("2021"));
        assert_eq!(groups.get(0), None, "there is no group zero");
    }

    #[test]
    fn a_pattern_without_groups_yields_no_capture() {
        assert!(Pattern::insensitive(r"\d+").groups("123").is_none());
    }

    #[test]
    fn a_case_sensitive_pattern_ignores_lowercase() {
        let sensitive = Pattern::sensitive(r"\b[A-Z][A-Z0-9_]{4,}\b");
        assert_eq!(sensitive.all("HTTPS setup"), vec!["HTTPS"]);
        let insensitive = Pattern::insensitive(r"\b[A-Z][A-Z0-9_]{4,}\b");
        assert_eq!(insensitive.all("HTTPS setup").len(), 2);
    }

    #[test]
    fn all_matches_come_back_in_order() {
        let pattern = Pattern::sensitive(r"\b[A-Z][A-Z0-9_]{4,}\b");
        assert_eq!(
            pattern.all("ERR_ONE then HTTPS then TWO"),
            vec!["ERR_ONE", "HTTPS"]
        );
    }
}
