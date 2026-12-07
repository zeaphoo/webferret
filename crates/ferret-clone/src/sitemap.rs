//! Sitemap seeding.
//!
//! A sitemap is a hint, not a permission: every URL it names is still scope-checked and offered to
//! the same frontier. The parser accepts both the page form (`urlset`) and the index form
//! (`sitemapindex`), and stops a nested index after one level so a hostile or broken file cannot
//! spawn an unbounded fan-out.

use std::collections::HashSet;
use std::time::Duration;

use quick_xml::Reader;
use quick_xml::events::Event;
use url::Url;

use ferret_http::HttpClient;

use crate::urlmap::{Scope, UrlMap};

/// One parsed sitemap document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SitemapDoc {
    /// Page URLs from a `urlset`.
    pub pages: Vec<String>,
    /// Child sitemap URLs from a `sitemapindex`.
    pub children: Vec<String>,
}

/// Parse a sitemap document. A malformed document yields what was readable before the error, because
/// a sitemap is best-effort.
#[must_use]
pub fn parse(text: &str) -> SitemapDoc {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);

    let mut doc = SitemapDoc::default();
    let mut in_loc = false;
    let mut current = String::new();
    let mut is_index = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(event)) => match event.local_name().as_ref() {
                b"sitemapindex" => is_index = true,
                b"loc" => {
                    in_loc = true;
                    current.clear();
                }
                _ => {}
            },
            Ok(Event::Text(event)) => {
                if in_loc && let Ok(text) = event.unescape() {
                    current.push_str(&text);
                }
            }
            Ok(Event::CData(event)) => {
                if in_loc {
                    current.push_str(&String::from_utf8_lossy(&event));
                }
            }
            Ok(Event::End(event)) => {
                if event.local_name().as_ref() == b"loc" && in_loc {
                    in_loc = false;
                    let value = current.trim().to_string();
                    if !value.is_empty() {
                        if is_index {
                            doc.children.push(value);
                        } else {
                            doc.pages.push(value);
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    doc
}

/// The seed sitemaps for a site: the ones `robots.txt` advertises, then the conventional path.
#[must_use]
pub fn seeds(seed: &Url, robots: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = robots.into_iter().collect();
    let host = seed.host_str().unwrap_or_default();
    if !host.is_empty() {
        out.push(format!("{}://{host}/sitemap.xml", seed.scheme()));
    }
    out
}

/// Fetch sitemaps and return in-scope page URLs. The deadline bounds the whole walk.
pub async fn collect(
    http: &HttpClient,
    _seed: &Url,
    map: &UrlMap,
    seed_sitemaps: impl IntoIterator<Item = String>,
) -> Vec<Url> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut seen = HashSet::new();
    let mut queue: Vec<(String, usize)> = seed_sitemaps.into_iter().map(|url| (url, 0)).collect();
    let mut pages = Vec::new();

    while let Some((sitemap, depth)) = queue.pop() {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        if !seen.insert(sitemap.clone()) {
            continue;
        }
        let Ok(response) = http
            .get_with_cap(
                &sitemap,
                &[("Accept", "application/xml,text/xml,*/*")],
                1 << 20,
            )
            .await
        else {
            continue;
        };
        if !(200..300).contains(&response.status) {
            continue;
        }
        let doc = parse(&response.text());
        for page in doc.pages {
            if let Ok(url) = UrlMap::parse_seed(&page)
                && map.in_scope(&url)
            {
                pages.push(url);
            }
        }
        if depth == 0 {
            for child in doc.children {
                queue.push((child, depth + 1));
            }
        }
    }
    pages
}

/// The scope a caller normally uses for sitemap seeding.
#[must_use]
pub fn default_scope() -> Scope {
    Scope::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_urlset_is_read() {
        let doc = parse(
            r#"<?xml version="1.0"?><urlset><url><loc>https://example.com/a</loc></url><url><loc>https://example.com/b</loc></url></urlset>"#,
        );
        assert_eq!(
            doc.pages,
            ["https://example.com/a", "https://example.com/b"]
        );
        assert!(doc.children.is_empty());
    }

    #[test]
    fn a_sitemap_index_is_read() {
        let doc = parse(
            r#"<sitemapindex><sitemap><loc>https://example.com/a.xml</loc></sitemap><sitemap><loc>https://example.com/b.xml</loc></sitemap></sitemapindex>"#,
        );
        assert!(doc.pages.is_empty());
        assert_eq!(
            doc.children,
            ["https://example.com/a.xml", "https://example.com/b.xml"]
        );
    }

    #[test]
    fn a_malformed_document_is_harmless() {
        let doc = parse("<urlset><url><loc>https://example.com/a</loc>");
        assert_eq!(doc.pages, ["https://example.com/a"]);
    }

    #[test]
    fn the_conventional_sitemap_is_always_a_seed() {
        let seed = Url::parse("https://example.com/").expect("seed");
        let values = seeds(&seed, ["https://example.com/news.xml".to_string()]);
        assert_eq!(
            values,
            [
                "https://example.com/news.xml",
                "https://example.com/sitemap.xml"
            ]
        );
    }
}
