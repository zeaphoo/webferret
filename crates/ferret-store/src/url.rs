//! Cache keys.
//!
//! The normalization is ported from the reference line for line, quirks included,
//! because the unique index is on the *normalized* URL: two implementations that
//! disagree about what "the same page" means end up with two rows for one page and
//! neither can read the other's cache.

use ::url::Url;

/// Query parameters that identify a campaign rather than a page.
///
/// The reference's list, verbatim. Anything `utm_`-prefixed is also dropped, which
/// makes most of the explicit `utm_*` entries redundant — they are kept anyway so the
/// two lists stay comparable side by side.
const TRACKING_PARAMS: &[&str] = &[
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_content",
    "utm_term",
    "utm_id",
    "fbclid",
    "gclid",
    "msclkid",
    "mc_cid",
    "mc_eid",
];

/// The reference's normalization: scheme and host lowercased, a leading `www.`
/// stripped, tracking parameters removed, the rest sorted, and a trailing slash
/// dropped.
///
/// Returns the input unchanged when it is not a URL this can parse — a store that
/// refuses to cache an odd URL is worse than one that caches it under its own spelling.
pub fn normalize(raw: &str) -> String {
    let Ok(mut parsed) = Url::parse(raw) else {
        return raw.to_string();
    };

    let host = parsed
        .host_str()
        .map(|h| h.to_ascii_lowercase())
        .map(|h| h.strip_prefix("www.").map(str::to_string).unwrap_or(h));
    if let Some(host) = host {
        let _ = parsed.set_host(Some(&host));
    }

    let kept: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| !is_tracking(k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    parsed.set_query(None);
    if !kept.is_empty() {
        let mut sorted = kept;
        sorted.sort();
        let mut pairs = parsed.query_pairs_mut();
        for (k, v) in &sorted {
            pairs.append_pair(k, v);
        }
    }

    let mut out = parsed.to_string();
    let path = parsed.path().to_string();
    if path != "/" && out.ends_with('/') {
        out.pop();
    } else if path == "/" && parsed.query().is_none() && parsed.fragment().is_none() {
        // A bare origin: `https://example.com/` and `https://example.com` are one page.
        if let Some(stripped) = out.strip_suffix('/') {
            out = stripped.to_string();
        }
    }
    out
}

fn is_tracking(key: &str) -> bool {
    TRACKING_PARAMS.contains(&key) || key.starts_with("utm_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_and_host_case_fold() {
        assert_eq!(
            normalize("HTTPS://Example.COM/Path"),
            "https://example.com/Path"
        );
    }

    #[test]
    fn a_leading_www_is_dropped() {
        assert_eq!(
            normalize("https://www.example.com/a"),
            "https://example.com/a"
        );
        // Only a leading one: a host that contains www elsewhere keeps it.
        assert_eq!(
            normalize("https://www.example.com/www.x"),
            "https://example.com/www.x"
        );
    }

    #[test]
    fn tracking_parameters_are_removed() {
        assert_eq!(
            normalize("https://example.com/a?utm_source=news&utm_medium=email&a=1"),
            "https://example.com/a?a=1"
        );
        assert_eq!(
            normalize("https://example.com/a?fbclid=xyz"),
            "https://example.com/a"
        );
    }

    #[test]
    fn query_parameters_are_sorted() {
        assert_eq!(
            normalize("https://example.com/a?b=2&a=1"),
            "https://example.com/a?a=1&b=2"
        );
    }

    #[test]
    fn a_trailing_slash_is_dropped_except_at_the_root() {
        assert_eq!(normalize("https://example.com/a/"), "https://example.com/a");
        assert_eq!(normalize("https://example.com/"), "https://example.com");
    }

    #[test]
    fn different_pages_are_different_rows() {
        assert_ne!(
            normalize("https://example.com/a"),
            normalize("https://example.com/b")
        );
        assert_ne!(
            normalize("https://example.com/a?id=1"),
            normalize("https://example.com/a?id=2")
        );
        assert_ne!(
            normalize("https://example.com/a"),
            normalize("http://example.com/a"),
            "the scheme is part of the identity: an http page is not the https one"
        );
    }

    #[test]
    fn an_unparseable_url_is_kept_as_written() {
        assert_eq!(normalize("not a url"), "not a url");
    }

    /// One test per equivalence the requirement names, so a future simplification of
    /// the normalizer fails here rather than in a cache that quietly doubles.
    #[test]
    fn every_equivalence_the_requirement_lists_holds() {
        let a = normalize("https://WWW.Example.com/Path/?utm_source=x");
        let b = normalize("https://example.com/Path");
        assert_eq!(a, b);
    }

    /// The reference's trailing-slash rule looks only at the END of the serialized URL,
    /// so a slash before a query string survives. Faithful, tested, and worth knowing:
    /// `/Path/?a=1` and `/Path?a=1` are two rows.
    #[test]
    fn a_trailing_slash_before_a_query_survives() {
        assert_eq!(
            normalize("https://example.com/Path/?a=1"),
            "https://example.com/Path/?a=1"
        );
        assert_ne!(
            normalize("https://example.com/Path/?a=1"),
            normalize("https://example.com/Path?a=1")
        );
    }
}
