//! Sitemap discovery and parsing for `crawl --strategy=sitemap` and `map`.
//!
//! Sitemaps are XML, but not XML anyone can rely on: the documents in the wild carry BOMs,
//! namespace prefixes, unescaped ampersands and comments between every element. So the parser is
//! deliberately tolerant and regex-based, the same choice the reference makes. It extracts two
//! things — `<loc>` inside `<url>` blocks, and `<loc>` inside a `<sitemapindex>` — and ignores
//! everything else.
//!
//! `docs/spec/sitemaps.md` is the written form.

use std::sync::LazyLock;

use regex::Regex;

/// One URL advertised by a sitemap.
#[derive(Debug, Clone, PartialEq)]
pub struct SitemapEntry {
    pub url: String,
    /// `<lastmod>` as written. Not parsed: sitemaps use W3C dates in practice but the format
    /// allows a bare year, and rejecting those would drop the freshest signal a site gives.
    pub lastmod: Option<String>,
    /// `<priority>`, when it parses as a number.
    pub priority: Option<f64>,
}

/// What one sitemap document turned out to be.
#[derive(Debug, Clone, PartialEq)]
pub enum SitemapDoc {
    /// A `<urlset>`: the pages themselves.
    Urls(Vec<SitemapEntry>),
    /// A `<sitemapindex>`: further sitemaps, one level down.
    Index(Vec<String>),
    /// Neither, or a document with no `<loc>` in it.
    Empty,
}

static URL_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<url\b[^>]*>(.*?)</url>").expect("a literal pattern"));
static LOC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<loc>\s*([^<]+?)\s*</loc>").expect("a literal pattern"));
static LASTMOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<lastmod>\s*([^<]+?)\s*</lastmod>").expect("a literal pattern")
});
static PRIORITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<priority>\s*([^<]+?)\s*</priority>").expect("a literal pattern")
});

/// Parse one sitemap document.
///
/// The root element decides the interpretation. A document that contains `<sitemapindex` is an
/// index even if it also carries a stray `<url>` block; a document with neither root is `Empty`
/// rather than an error, because a 200 response with an HTML error page in it is common.
pub fn parse(xml: &str) -> SitemapDoc {
    if xml.trim().is_empty() {
        return SitemapDoc::Empty;
    }
    if xml.contains("<sitemapindex") {
        let mut urls = Vec::new();
        for capture in LOC.captures_iter(xml) {
            let loc = capture[1].trim();
            if !loc.is_empty() {
                urls.push(loc.to_string());
            }
        }
        return if urls.is_empty() {
            SitemapDoc::Empty
        } else {
            SitemapDoc::Index(urls)
        };
    }
    if !xml.contains("<urlset") && !xml.contains("<loc>") {
        return SitemapDoc::Empty;
    }

    let mut entries = Vec::new();
    for block in URL_BLOCK.captures_iter(xml) {
        let body = &block[1];
        let Some(loc) = LOC
            .captures(body)
            .map(|c| c[1].trim().to_string())
            .filter(|loc| !loc.is_empty())
        else {
            continue;
        };
        let lastmod = LASTMOD
            .captures(body)
            .map(|c| c[1].trim().to_string())
            .filter(|v| !v.is_empty());
        let priority = PRIORITY
            .captures(body)
            .and_then(|c| c[1].trim().parse::<f64>().ok())
            .filter(|p| p.is_finite());
        entries.push(SitemapEntry {
            url: loc,
            lastmod,
            priority,
        });
    }
    if entries.is_empty() {
        SitemapDoc::Empty
    } else {
        SitemapDoc::Urls(entries)
    }
}

/// Order entries so the pages that survive a page budget are the ones a site last touched.
///
/// `lastmod` descending is primary, `priority` descending breaks ties, and document order breaks
/// everything else. Sitemaps are commonly emitted alphabetically, which would otherwise spend the
/// budget on the first letters of the alphabet.
pub fn sort_entries(entries: &mut [SitemapEntry]) {
    entries.sort_by(|a, b| {
        let a_last = a.lastmod.as_deref();
        let b_last = b.lastmod.as_deref();
        match (a_last, b_last) {
            (Some(_), None) => return std::cmp::Ordering::Less,
            (None, Some(_)) => return std::cmp::Ordering::Greater,
            (Some(a), Some(b)) => {
                let by_last = b.cmp(a);
                if by_last != std::cmp::Ordering::Equal {
                    return by_last;
                }
            }
            (None, None) => {}
        }
        b.priority
            .partial_cmp(&a.priority)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

/// The sitemap URLs a `robots.txt` advertises, in document order.
///
/// `robots.sitemaps()` already keeps them; this is the one place that decides whether a probe of
/// `/sitemap.xml` should be added, so two callers cannot disagree about it.
pub fn candidates(robots_sitemaps: &[String], origin: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for url in robots_sitemaps {
        let url = url.trim();
        if !url.is_empty() && !out.iter().any(|existing| existing == url) {
            out.push(url.to_string());
        }
    }
    let probe = format!("{origin}/sitemap.xml");
    if !out.iter().any(|existing| existing == &probe) {
        out.push(probe);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_urlset_yields_urls_lastmod_and_priority() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
            <urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
              <url><loc>https://e.com/b</loc><lastmod>2026-05-01</lastmod><priority>0.8</priority></url>
              <url><loc> https://e.com/a </loc></url>
              <url><priority>0.5</priority></url>
            </urlset>"#;
        let SitemapDoc::Urls(entries) = parse(xml) else {
            panic!("a urlset")
        };
        assert_eq!(entries.len(), 2, "an entry without a loc is dropped");
        assert_eq!(entries[0].url, "https://e.com/b");
        assert_eq!(entries[0].lastmod.as_deref(), Some("2026-05-01"));
        assert_eq!(entries[0].priority, Some(0.8));
        assert_eq!(entries[1].url, "https://e.com/a");
    }

    #[test]
    fn an_index_yields_its_children_and_is_not_read_as_urls() {
        let xml = r#"<sitemapindex><sitemap><loc>https://e.com/s1.xml</loc></sitemap>
            <sitemap><loc>https://e.com/s2.xml</loc></sitemap></sitemapindex>"#;
        let SitemapDoc::Index(children) = parse(xml) else {
            panic!("an index")
        };
        assert_eq!(
            children,
            vec!["https://e.com/s1.xml", "https://e.com/s2.xml"]
        );
    }

    #[test]
    fn rubbish_is_empty_rather_than_an_error() {
        assert_eq!(parse(""), SitemapDoc::Empty);
        assert_eq!(parse("<html><body>404</body></html>"), SitemapDoc::Empty);
        assert_eq!(parse("<urlset></urlset>"), SitemapDoc::Empty);
    }

    #[test]
    fn fresh_pages_come_first_then_priority_then_document_order() {
        let mut entries = vec![
            SitemapEntry {
                url: "old".into(),
                lastmod: Some("2020-01-01".into()),
                priority: Some(0.9),
            },
            SitemapEntry {
                url: "new".into(),
                lastmod: Some("2026-01-01".into()),
                priority: None,
            },
            SitemapEntry {
                url: "tie-a".into(),
                lastmod: None,
                priority: Some(0.7),
            },
            SitemapEntry {
                url: "tie-b".into(),
                lastmod: None,
                priority: Some(0.7),
            },
        ];
        sort_entries(&mut entries);
        assert_eq!(
            entries.iter().map(|e| e.url.as_str()).collect::<Vec<_>>(),
            vec!["new", "old", "tie-a", "tie-b"]
        );
    }

    #[test]
    fn robots_sitemaps_win_and_the_probe_is_added_once() {
        let discovered = candidates(
            &[
                "https://e.com/a.xml".into(),
                " https://e.com/a.xml ".into(),
                String::new(),
            ],
            "https://e.com",
        );
        assert_eq!(
            discovered,
            vec!["https://e.com/a.xml", "https://e.com/sitemap.xml"]
        );
        let with_probe = candidates(&["https://e.com/sitemap.xml".into()], "https://e.com");
        assert_eq!(with_probe, vec!["https://e.com/sitemap.xml"]);
    }
}
