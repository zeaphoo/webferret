//! Documentation pages: MDN and the four static-site generators documentation is usually built with.
//!
//! A documentation page is a small article inside a large frame — a navigation column, a table of
//! contents, a version picker, a "previous / next" footer and a breadcrumb. The frame is wider than
//! the article, so the generic pass finds the frame. These profiles name the article, which is the
//! whole extractor.
//!
//! # Detection, and why it is by markup
//!
//! Docusaurus, MkDocs, Sphinx and GitBook are deployed on thousands of hosts each. A host list would
//! be a list that is always wrong, so a profile matches on the markup the generator emits
//! (`docs-sidebar`, `md-content`, `page-body`, …) and the host is only consulted for MDN, which is one
//! site. A marker that also appears on an unrelated page would mis-scope it, so the markers are the
//! generator's own class names, not generic words like "docs".

use std::sync::OnceLock;

use serde_json::json;

use super::{Extractor, Outcome, Profile, SitePage, collapse, first_text, is_host, markdown};

pub(crate) static DOCS: Docs = Docs;

pub(crate) struct Docs;

/// The profiles in dispatch order. MDN first: its hosts are exact, and a page on MDN that happens to
/// carry a Docusaurus marker (an embedded sample, a migration post) is still an MDN page.
const PROFILES: [Profile; 5] = [
    Profile {
        name: "mdn",
        hosts: &["developer.mozilla.org"],
        markers: &[],
        content: &[
            "article.main-page-content",
            "main#content article",
            "main#content",
            ".section-content",
            "[role='main'] article",
        ],
        strip: &[
            "nav",
            "aside",
            ".sidebar",
            ".sidebar-container",
            "[class*='sidebar']",
            "[id*='sidebar']",
            "header",
            "footer",
            ".bc-head",
            ".metadata",
            ".breadcrumbs-container",
            ".toc",
            ".document-toc",
            "nav.toc",
        ],
    },
    Profile {
        name: "docusaurus",
        hosts: &[],
        markers: &["docs-sidebar", "data-docusaurus-page", "docusaurus"],
        content: &[".markdown", "article", "main"],
        strip: &[
            "nav",
            ".docs-sidebar",
            ".sidebar",
            ".toc-wrapper",
            ".table-of-contents",
            ".version-picker",
            ".pagination-nav",
            "header",
            "footer",
        ],
    },
    Profile {
        name: "mkdocs",
        hosts: &[],
        markers: &["md-content"],
        content: &[".md-content", "article[role='main']"],
        strip: &[
            "nav",
            ".md-sidebar",
            ".md-header",
            ".md-footer",
            ".md-nav",
            ".toc",
        ],
    },
    Profile {
        name: "sphinx",
        hosts: &[],
        markers: &[
            "class=\"document\"",
            "class='document'",
            "sphinxsidebar",
            "rst-content",
        ],
        content: &[".document", ".body", "div[role='main']"],
        strip: &[
            "nav",
            ".sphinxsidebar",
            ".sidebar",
            ".related",
            ".headerlink",
            ".viewcode-link",
            "footer",
        ],
    },
    Profile {
        name: "gitbook",
        hosts: &[],
        markers: &["page-body", "gitbook"],
        content: &[".page-body", "article", "main"],
        strip: &["nav", ".book-summary", ".page-footer", "header", "footer"],
    },
];

impl Extractor for Docs {
    fn read(&self, html: &str, url: &url::Url) -> Outcome {
        for profile in &PROFILES {
            if !matches(profile, html, url) {
                continue;
            }
            if let Some(page) = read_profile(profile, html) {
                return Outcome::Hit(page);
            }
        }
        // A documentation host that produced nothing is not a block page; it is a page this build did
        // not recognise, and the generic pass is the right answer for it.
        Outcome::NoMatch
    }
}

fn matches(profile: &Profile, html: &str, url: &url::Url) -> bool {
    if !profile.hosts.is_empty() {
        return profile.hosts.iter().any(|host| is_host(url, host));
    }
    profile.markers.iter().any(|marker| html.contains(marker))
}

fn read_profile(profile: &Profile, html: &str) -> Option<SitePage> {
    let mut document = scraper::Html::parse_document(html);

    // The title is resolved before stripping: several of the strip selectors remove elements that
    // carry the page's own heading (`header` on some themes), and a title computed afterwards is the
    // site name.
    let title = resolve_title(&document).map(|title| strip_suffix(&title))?;
    if title.is_empty() {
        return None;
    }

    strip(&mut document, profile.strip);

    let region = profile
        .content
        .iter()
        .find_map(|css| document.select(&parse(css)).next())?;
    let content_html = region.inner_html();
    let body = markdown(&content_html);
    let body = body.trim();
    if body.is_empty() {
        return None;
    }

    let headings = region.select(&parse("h1, h2, h3")).count();
    let code_blocks = region.select(&parse("pre")).count();
    let record = json!({
        "kind": "documentation",
        "framework": profile.name,
        "headings": headings,
        "code_blocks": code_blocks,
    });

    Some(SitePage {
        extractor: profile.name,
        title,
        markdown: body.to_string(),
        content_html,
        record,
    })
}

/// The page's own heading: the article's `h1`, then the document's, then `og:title`.
fn resolve_title(document: &scraper::Html) -> Option<String> {
    let heading = first_text(document, &["article h1", "main h1", "h1", "title"])?;
    // MDN and most generators suffix the document title with the site name: `Array | MDN`. The
    // heading usually wins before this, and a `<title>`-derived name should not carry the suffix.
    Some(collapse(&heading))
}

/// `Array - JavaScript | MDN` → `Array - JavaScript`, in the two separators generators use.
fn strip_suffix(title: &str) -> String {
    match title.rsplit_once(" | ") {
        Some((head, _)) if !head.trim().is_empty() => head.trim().to_string(),
        _ => title.trim().to_string(),
    }
}

/// Remove every element matching one of `selectors`, from the whole document.
///
/// Whole-document rather than region-scoped because the region is chosen afterwards: the shallowest
/// matching region on a docs page is often its `main`, and stripping its children first makes the
/// shallowest match the article. A content region that itself matched a strip selector would be a
/// contradiction in the profile table, not a runtime case.
fn strip(document: &mut scraper::Html, selectors: &[&str]) {
    for css in selectors {
        let ids: Vec<_> = document
            .select(&parse(css))
            .map(|element| element.id())
            .collect();
        for id in ids {
            if let Some(mut node) = document.tree.get_mut(id) {
                node.detach();
            }
        }
    }
}

fn parse(css: &str) -> scraper::Selector {
    static CACHE: OnceLock<std::sync::Mutex<std::collections::HashMap<String, scraper::Selector>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    if let Some(selector) = cache.lock().expect("selector cache").get(css) {
        return selector.clone();
    }
    let selector = scraper::Selector::parse(css)
        .unwrap_or_else(|error| panic!("selector {css:?} in the docs profile table: {error}"));
    cache
        .lock()
        .expect("selector cache")
        .insert(css.to_string(), selector.clone());
    selector
}
