//! Narrowing a fused result set: domain allow/deny, strict date bounds, an exact phrase.
//!
//! These filters run **after** fusion and **before** telemetry and truncation, so the counts a
//! caller reads describe the answer they received rather than the answer that was almost
//! returned. The same rules are applied to a cache replay, because a stored answer was not
//! stored with the filter that is being asked for now.
//!
//! `docs/spec/search-filters.md` is the written form.

use ferret_core::search::SearchResultItem;

/// Everything a `search` call can narrow by. Empty means no narrowing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResultFilters {
    /// Hosts to keep. Empty means every host is eligible.
    pub include_domains: Vec<String>,
    /// Hosts to drop. An exclude always wins over an include.
    pub exclude_domains: Vec<String>,
    /// Drop a result whose title or snippet does not contain the query's phrase.
    pub exact_match: bool,
    /// Inclusive `YYYY-MM-DD` bound on a result's known publication date.
    pub from_date: Option<String>,
    /// Inclusive `YYYY-MM-DD` bound on a result's known publication date.
    pub to_date: Option<String>,
}

impl ResultFilters {
    pub fn is_empty(&self) -> bool {
        self.include_domains.is_empty()
            && self.exclude_domains.is_empty()
            && !self.exact_match
            && self.from_date.is_none()
            && self.to_date.is_none()
    }

    /// Whether one result survives every narrow that is set.
    ///
    /// `query` is the display query; `exact_match` derives its phrase from it.
    pub fn accepts(&self, item: &SearchResultItem, query: &str) -> bool {
        if (!self.include_domains.is_empty() || !self.exclude_domains.is_empty())
            && !domain_allowed(&item.url, &self.include_domains, &self.exclude_domains)
        {
            return false;
        }
        if self.exact_match && !phrase_matches(item, query) {
            return false;
        }
        if self.from_date.is_some() || self.to_date.is_some() {
            let published = item.published_date.as_deref().or_else(|| {
                item.freshness_signal
                    .as_ref()
                    .map(|s| s.published_date.as_str())
            });
            // An undated page passes: the bound is a precision filter, not a claim that
            // every page states a date.
            if let Some(date) = published
                && !date_in_range(date, self.from_date.as_deref(), self.to_date.as_deref())
            {
                return false;
            }
        }
        true
    }
}

/// Host matching for domain filters.
///
/// A host matches an entry when it is the entry or a subdomain of it. An exclude entry wins
/// over any include entry. A URL without a host matches nothing, and survives only when no
/// include list was given.
pub fn domain_allowed(url: &str, include: &[String], exclude: &[String]) -> bool {
    let host = host_of(url);
    let matches = |entry: &str| {
        let entry = normalize_domain(entry);
        !entry.is_empty()
            && host
                .as_deref()
                .is_some_and(|h| h == entry || h.ends_with(&format!(".{entry}")))
    };
    if !include.is_empty() && !include.iter().any(|entry| matches(entry)) {
        return false;
    }
    !exclude.iter().any(|entry| matches(entry))
}

fn host_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    Some(host.trim_end_matches('.').to_string())
}

/// An entry may be written as `example.com`, `www.example.com`, or a full URL. The scheme and
/// path are dropped; the host is kept exactly as written, because `www.` is a different host.
pub fn normalize_domain(entry: &str) -> String {
    let entry = entry.trim().to_ascii_lowercase();
    let entry = match entry.split_once("://") {
        Some((_, rest)) => rest.split('/').next().unwrap_or(rest).to_string(),
        None => entry.split('/').next().unwrap_or(&entry).to_string(),
    };
    entry
        .split(':')
        .next()
        .unwrap_or(&entry)
        .trim()
        .trim_end_matches('.')
        .to_string()
}

/// True when a result's title or snippet contains the query's phrase.
///
/// A phrase is the first double-quoted run in the query, or the whole query when it has none.
/// Text is compared lowercased with whitespace collapsed, and a hyphen is also tried as a space
/// so `sqlite-vec` and `sqlite vec` are the same phrase.
pub fn phrase_matches(item: &SearchResultItem, query: &str) -> bool {
    let Some(phrase) = exact_phrase(query) else {
        return true;
    };
    let text = normalize_text(&format!("{} {}", item.title, item.snippet));
    let phrase = normalize_text(&phrase);
    if phrase.is_empty() || text.contains(&phrase) {
        return true;
    }
    let phrase_loose = phrase.replace('-', " ");
    let text_loose = text.replace('-', " ");
    text_loose.contains(&phrase_loose)
}

/// The phrase `exact_match` enforces: the first quoted run, else the whole query.
pub fn exact_phrase(query: &str) -> Option<String> {
    let mut chars = query.char_indices();
    let mut start = None;
    for (at, c) in chars.by_ref() {
        if c == '"' {
            start = Some(at + 1);
            break;
        }
    }
    if let Some(start) = start
        && let Some(offset) = query[start..].find('"')
        && offset > 0
    {
        return Some(query[start..start + offset].to_string());
    }
    // An empty phrase would drop every result while reading like a filter that matched
    // nothing. A query with nothing to quote is not an exact-match request at all.
    let whole = query.trim().trim_matches('"').trim();
    (!whole.is_empty()).then(|| whole.to_string())
}

fn normalize_text(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// `YYYY-MM-DD` bounds, inclusive, against a result's publication date.
///
/// The date is compared as text: both sides are ISO dates, so lexicographic order is
/// chronological order. A date that does not start with ten ISO-shaped characters is not judged —
/// an unparseable date is not evidence that the page is out of range.
pub fn date_in_range(date: &str, from: Option<&str>, to: Option<&str>) -> bool {
    let Some(date) = iso_date(date) else {
        return true;
    };
    if let Some(from) = from
        && date < from
    {
        return false;
    }
    if let Some(to) = to
        && date > to
    {
        return false;
    }
    true
}

/// The leading `YYYY-MM-DD` of a timestamp, when it has one.
pub fn iso_date(raw: &str) -> Option<&str> {
    let head = raw.trim().get(..10)?;
    let bytes = head.as_bytes();
    let shaped = bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit);
    shaped.then_some(head)
}

/// True for a well-formed `YYYY-MM-DD` date with a real month and day.
pub fn is_valid_date(raw: &str) -> bool {
    if raw.len() != 10 || iso_date(raw).is_none() {
        return false;
    }
    let month: u32 = raw[5..7].parse().unwrap_or(0);
    let day: u32 = raw[8..10].parse().unwrap_or(0);
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

/// The `from_date` a `time_range` resolves to, against `now`.
pub fn from_date_for_time_range(range: ferret_core::TimeRange) -> String {
    crate::intent::Offset::now().days_ago(range.days())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_core::search::{EvidenceComponents, EvidenceScore};

    fn result(url: &str, title: &str, snippet: &str) -> SearchResultItem {
        SearchResultItem {
            title: title.into(),
            url: url.into(),
            snippet: snippet.into(),
            relevance_score: 1.0,
            evidence_score: EvidenceScore {
                components: EvidenceComponents {
                    base_rrf: 1.0,
                    context_cosine: 0.0,
                    cross_encoder: None,
                    domain_quality: 1.0,
                    engine_consensus: 1,
                    lexical_alignment: 1.0,
                    rare_terms: 1.0,
                    recency_boost: 1.0,
                },
                explanation: String::new(),
                r#final: 1.0,
            },
            published_date: None,
            freshness_signal: None,
            content_from_snippet: None,
            content_truncated: None,
            markdown_content: None,
            fetch_failed: None,
            cached_at: None,
            image_url: None,
            image_alt: None,
            thumbnail_url: None,
            width: None,
            height: None,
        }
    }

    #[test]
    fn a_subdomain_matches_and_an_exclude_wins() {
        let item = result("https://docs.example.com/x", "t", "s");
        assert!(domain_allowed(&item.url, &["example.com".into()], &[]));
        assert!(!domain_allowed(
            &item.url,
            &["example.com".into()],
            &["docs.example.com".into()]
        ));
        assert!(!domain_allowed(&item.url, &["other.com".into()], &[]));
        // A suffix is only a subdomain boundary, not a string suffix.
        assert!(!domain_allowed(&item.url, &["ample.com".into()], &[]));
    }

    #[test]
    fn an_entry_may_be_a_full_url() {
        assert_eq!(
            normalize_domain("https://Example.COM/path?x=1"),
            "example.com"
        );
        assert_eq!(normalize_domain(" example.com. "), "example.com");
    }

    #[test]
    fn exact_match_uses_the_quoted_run_or_the_whole_query() {
        assert_eq!(
            exact_phrase(r#"fix "sqlite-vec" size"#).as_deref(),
            Some("sqlite-vec")
        );
        assert_eq!(
            exact_phrase("rust async runtime").as_deref(),
            Some("rust async runtime")
        );
        let item = result("https://e.test", "SQLite vec index", "sizes");
        assert!(phrase_matches(&item, "sqlite-vec"));
        assert!(phrase_matches(&item, "sqlite vec"));
        assert!(!phrase_matches(&item, "postgres"));
    }

    #[test]
    fn an_undated_page_passes_a_date_bound_but_a_dated_one_does_not() {
        let mut item = result("https://e.test", "t", "s");
        assert!(date_in_range("not a date", Some("2020-01-01"), None));
        item.published_date = Some("2019-12-31".into());
        assert!(
            !ResultFilters {
                from_date: Some("2020-01-01".into()),
                ..Default::default()
            }
            .accepts(&item, "t")
        );
        item.published_date = Some("2024-05-01".into());
        assert!(
            ResultFilters {
                to_date: Some("2024-12-31".into()),
                ..Default::default()
            }
            .accepts(&item, "t")
        );
    }

    #[test]
    fn a_date_is_validated_before_it_becomes_a_bound() {
        assert!(is_valid_date("2026-06-15"));
        assert!(!is_valid_date("2026-13-15"));
        assert!(!is_valid_date("2026-6-15"));
        assert!(!is_valid_date("today"));
    }
}
