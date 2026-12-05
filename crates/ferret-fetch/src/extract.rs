//! Extraction: one parse, three projections.
//!
//! A body is parsed once. Markdown, metadata and links are all read from that one
//! DOM, because parsing three times triples the cost of the most expensive step in
//! a fetch and lets the three outputs disagree about what the page said.
//!
//! Readability heuristics come from `dom_smoothie`; markdown rendering from `htmd`.
//! Both differ from the reference's `defuddle` + `readability` stack, so the
//! *structure* of the output is contract while the exact prose is not — `m1` owns
//! measuring that gap against the captured fetch goldens.

use std::collections::BTreeSet;

use ferret_core::fetch::PageMetadata;
use scraper::{Html, Selector};
use sha2::{Digest, Sha256};

/// Caps on auxiliary output. A documentation page can carry thousands of links;
/// returning all of them buries the body that was actually asked for.
pub const MAX_LINKS: usize = 200;
pub const MAX_IMAGES: usize = 100;

#[derive(Debug, Clone, Default)]
pub struct Extracted {
    pub title: String,
    pub markdown: String,
    pub metadata: PageMetadata,
    pub links: Vec<String>,
    pub images: Vec<String>,
    /// SHA-256 of the markdown, so a caller can detect change without comparing prose.
    pub content_hash: String,
    /// Approximate prose length, used to judge whether a shell was rendered.
    pub text_length: usize,
    /// True when the page looks like an unrendered app shell.
    ///
    /// Decided from the DOM, not from the markdown: a link directory is also
    /// mostly link markup, but it has no app mount point. The two signals together
    /// are what separate "needs a browser" from "is a list of links".
    pub is_thin: bool,
}

/// Extract everything from one HTML body.
///
/// `base_url` is used to make relative links absolute; a link the caller cannot
/// follow is not a link.
pub fn extract(html: &str, base_url: &str) -> Extracted {
    let doc = Html::parse_document(html);

    let title = extract_title(&doc);
    let metadata = extract_metadata(&doc, base_url);

    // Readability narrows to the article, falling back to the body when it cannot
    // find one. A page whose readability pass fails still has prose somewhere, and
    // an empty markdown for a readable page would be a worse answer than a noisy one.
    let article_html = readability_content(html, base_url);
    let markdown = render_markdown(&article_html)
        // Fall back to the body, never the whole document: rendering the document
        // makes `<title>` the entire body of a shell page, which then reads as
        // "some content" and hides the fact that nothing rendered.
        .or_else(|| render_markdown(&body_inner_html(&doc)))
        .unwrap_or_default();
    let text_length = markdown.split_whitespace().map(str::len).sum::<usize>();
    let is_thin = text_length < 200 && has_app_shell_marker(html);

    // Links come from the article, not the whole document. The capture is what says so:
    // the reference reports 11 links for a Rust Book chapter and they begin with
    // `#listing-4-1`, an anchor inside the prose. Collecting document-wide gave 27 and led
    // a crawl to `/about` instead of the chapter's own "previous" link.
    let mut links: Vec<String> = Vec::new();
    let article_doc = Html::parse_document(&article_html);
    collect_links(&article_doc, base_url, &mut links);
    if links.is_empty() {
        // Readability found no article: the document's links are better than none.
        collect_links(&doc, base_url, &mut links);
    }
    let mut images = BTreeSet::new();
    collect_images(&doc, base_url, &mut images);

    Extracted {
        title,
        content_hash: sha256_hex(markdown.as_bytes()),
        metadata,
        links: links.into_iter().take(MAX_LINKS).collect(),
        images: images.into_iter().take(MAX_IMAGES).collect(),
        text_length,
        is_thin,
        markdown,
    }
}

/// The inner HTML of `<body>`, or an empty string when there is none.
fn body_inner_html(doc: &Html) -> String {
    Selector::parse("body")
        .ok()
        .and_then(|sel| doc.select(&sel).next())
        .map(|el| el.inner_html())
        .unwrap_or_default()
}

/// Markers that mean "this page mounts its content with JavaScript".
///
/// Kept as a small explicit list rather than a heuristic on script count: a
/// marketing page has many scripts and no mount point, and escalating it to a
/// browser would be a waste of a whole tier.
fn has_app_shell_marker(html: &str) -> bool {
    const MARKERS: &[&str] = &[
        "id=\"root\"",
        "id=\"app\"",
        "id=\"__next\"",
        "__NEXT_DATA__",
        "data-reactroot",
        "ng-version",
        "id=\"svelte\"",
        "window.__NUXT__",
    ];
    MARKERS.iter().any(|m| html.contains(m))
}

fn readability_content(html: &str, base_url: &str) -> String {
    match dom_smoothie::Readability::new(html, Some(base_url), None) {
        Ok(mut reader) => match reader.parse() {
            Ok(article) => article.content.to_string(),
            Err(_) => String::new(),
        },
        Err(_) => String::new(),
    }
}

fn render_markdown(html: &str) -> Option<String> {
    if html.trim().is_empty() {
        return None;
    }
    let md = htmd::convert(html).ok()?;
    // Collapse the runs of blank lines readability and the converter both emit.
    let mut out = String::with_capacity(md.len());
    let mut blank = 0;
    for line in md.lines() {
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    Some(out.trim().to_string())
}

fn extract_title(doc: &Html) -> String {
    if let Some(content) = meta_content(doc, "property", "og:title") {
        return content;
    }
    if let Some(text) = first_text(doc, "title") {
        return text;
    }
    first_text(doc, "h1").unwrap_or_default()
}

/// The trimmed text of the first match, or `None` when it is absent or blank.
fn first_text(doc: &Html, selector: &str) -> Option<String> {
    let sel = Selector::parse(selector).ok()?;
    let text = doc.select(&sel).next()?.text().collect::<String>();
    let text = text.trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

fn extract_metadata(doc: &Html, base_url: &str) -> PageMetadata {
    PageMetadata {
        title: non_empty(extract_title(doc)),
        description: meta_content(doc, "name", "description")
            .or_else(|| meta_content(doc, "property", "og:description")),
        author: meta_content(doc, "name", "author")
            .or_else(|| meta_content(doc, "property", "article:author")),
        date: meta_content(doc, "property", "article:published_time")
            .or_else(|| meta_content(doc, "name", "date"))
            .or_else(|| meta_content(doc, "itemprop", "datePublished")),
        language: extract_language(doc),
        og_image: meta_content(doc, "property", "og:image").map(|v| absolutise(&v, base_url)),
        og_type: meta_content(doc, "property", "og:type"),
        canonical_url: extract_canonical(doc, base_url),
    }
}

fn non_empty(s: String) -> Option<String> {
    if s.trim().is_empty() { None } else { Some(s) }
}

fn meta_content(doc: &Html, key_attr: &str, key_value: &str) -> Option<String> {
    let selector = format!("meta[{key_attr}='{key_value}']");
    let sel = Selector::parse(&selector).ok()?;
    doc.select(&sel)
        .next()
        .and_then(|el| el.value().attr("content"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn extract_language(doc: &Html) -> Option<String> {
    if let Some(lang) = Selector::parse("html")
        .ok()
        .and_then(|sel| doc.select(&sel).next())
        .and_then(|el| el.value().attr("lang"))
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        return Some(lang.to_string());
    }
    meta_content(doc, "http-equiv", "content-language")
}

fn extract_canonical(doc: &Html, base_url: &str) -> Option<String> {
    let sel = Selector::parse("link[rel='canonical']").ok()?;
    doc.select(&sel)
        .next()
        .and_then(|el| el.value().attr("href"))
        .map(|h| absolutise(h, base_url))
        .filter(|s| !s.is_empty())
}

/// Every link, in document order.
///
/// Two properties matter and both came from the capture. **Order**: these are the order a
/// reader meets them, and a crawler that visits a sorted list visits a different site — the
/// reference's crawl of a docs page follows its "previous chapter" link, ours followed
/// `/about` because alphabetical order put it first. **In-page anchors**: `#listing-4-1`
/// absolutises to a URL on the same page and is kept, because that is what the reference
/// reports; dropping it changed the captured link count from 11 to 10.
fn collect_links(doc: &Html, base_url: &str, out: &mut Vec<String>) {
    let Ok(sel) = Selector::parse("a[href]") else {
        return;
    };
    for el in doc.select(&sel) {
        if out.len() >= MAX_LINKS {
            break;
        }
        let Some(href) = el.value().attr("href") else {
            continue;
        };
        let href = href.trim();
        if href.is_empty() || href.starts_with("javascript:") {
            continue;
        }
        let absolute = absolutise(href, base_url);
        if (absolute.starts_with("http://") || absolute.starts_with("https://"))
            && !out.contains(&absolute)
        {
            out.push(absolute);
        }
    }
}

fn collect_images(doc: &Html, base_url: &str, out: &mut BTreeSet<String>) {
    let Ok(sel) = Selector::parse("img[src]") else {
        return;
    };
    for el in doc.select(&sel) {
        if out.len() >= MAX_IMAGES {
            break;
        }
        let Some(src) = el.value().attr("src") else {
            continue;
        };
        let src = src.trim();
        if src.is_empty() || src.starts_with("data:") {
            continue;
        }
        let absolute = absolutise(src, base_url);
        if absolute.starts_with("http://") || absolute.starts_with("https://") {
            out.insert(absolute);
        }
    }
}

/// Resolve a possibly-relative reference against the page URL.
fn absolutise(reference: &str, base_url: &str) -> String {
    let reference = reference.trim();
    if reference.starts_with("http://") || reference.starts_with("https://") {
        return reference.to_string();
    }
    if reference.starts_with("//") {
        return format!("https:{reference}");
    }
    match url::Url::parse(base_url).and_then(|base| base.join(reference)) {
        Ok(u) => u.to_string(),
        Err(_) => reference.to_string(),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARTICLE: &str = r#"
    <html lang="en"><head>
      <title>Understanding Ownership</title>
      <meta name="description" content="A chapter about memory.">
      <meta name="author" content="The Rust Team">
      <meta property="og:type" content="article">
      <meta property="og:image" content="/img/cover.png">
      <link rel="canonical" href="https://doc.example/ownership">
    </head><body>
      <nav><a href="/start">Start</a><a href="https://other.example/x">Other</a></nav>
      <article>
        <h1>Understanding Ownership</h1>
        <p>Ownership is a set of rules that govern how a Rust program manages memory.</p>
        <p>Each value in Rust has a single owner. When the owner goes out of scope the value is dropped.</p>
        <img src="images/diagram.png" alt="diagram">
      </article>
      <footer>copyright</footer>
    </body></html>
    "#;

    #[test]
    fn a_readable_article_yields_non_empty_markdown() {
        let e = extract(ARTICLE, "https://doc.example/ownership");
        assert!(!e.markdown.trim().is_empty());
        assert!(e.markdown.contains("Ownership"));
        assert!(e.title.contains("Understanding Ownership"));
    }

    #[test]
    fn relative_links_and_images_become_absolute() {
        let e = extract(ARTICLE, "https://doc.example/ownership");
        assert!(e.links.iter().any(|l| l == "https://doc.example/start"));
        assert!(
            e.images
                .iter()
                .any(|i| i == "https://doc.example/images/diagram.png")
        );
        for l in &e.links {
            assert!(l.starts_with("http"), "not absolute: {l}");
        }
    }

    #[test]
    fn metadata_is_read_from_the_head() {
        let e = extract(ARTICLE, "https://doc.example/ownership");
        assert_eq!(
            e.metadata.description.as_deref(),
            Some("A chapter about memory.")
        );
        assert_eq!(e.metadata.author.as_deref(), Some("The Rust Team"));
        assert_eq!(e.metadata.og_type.as_deref(), Some("article"));
        assert_eq!(e.metadata.language.as_deref(), Some("en"));
        assert_eq!(
            e.metadata.canonical_url.as_deref(),
            Some("https://doc.example/ownership")
        );
        assert_eq!(
            e.metadata.og_image.as_deref(),
            Some("https://doc.example/img/cover.png")
        );
    }

    #[test]
    fn the_content_hash_tracks_the_markdown() {
        let a = extract(ARTICLE, "https://doc.example/ownership");
        let b = extract(ARTICLE, "https://doc.example/ownership");
        assert_eq!(a.content_hash, b.content_hash);
        assert_eq!(a.content_hash.len(), 64, "sha256 hex");

        let changed = ARTICLE.replace("single owner", "unique owner");
        let c = extract(&changed, "https://doc.example/ownership");
        assert_ne!(a.content_hash, c.content_hash);
    }

    #[test]
    fn a_page_with_no_prose_yields_empty_markdown_and_still_succeeds() {
        let shell =
            "<html><head><title>App</title></head><body><div id=\"root\"></div></body></html>";
        let e = extract(shell, "https://app.example/");
        assert!(e.markdown.trim().is_empty(), "got: {:?}", e.markdown);
        assert_eq!(e.text_length, 0);
    }

    /// `javascript:` is not a link. An in-page anchor IS one: it absolutises onto its own
    /// page, which is what the capture shows the reference reporting (`#listing-4-1`).
    #[test]
    fn javascript_links_are_skipped_and_anchors_are_kept() {
        let html =
            r##"<a href="#top">top</a><a href="javascript:void(0)">x</a><a href="/real">real</a>"##;
        let e = extract(html, "https://ex.example/p");
        assert_eq!(
            e.links,
            vec![
                "https://ex.example/p#top".to_string(),
                "https://ex.example/real".to_string()
            ],
            "document order, anchors absolutised, javascript: dropped"
        );
    }

    #[test]
    fn data_uri_images_are_skipped() {
        let html = r#"<img src="data:image/png;base64,AAAA"><img src="/a.png">"#;
        let e = extract(html, "https://ex.example/p");
        assert_eq!(e.images, vec!["https://ex.example/a.png".to_string()]);
    }

    #[test]
    fn auxiliary_arrays_are_capped() {
        let mut html = String::from("<html><body>");
        for i in 0..(MAX_LINKS + 50) {
            html.push_str(&format!("<a href=\"/l{i}\">l</a>"));
        }
        html.push_str("</body></html>");
        let e = extract(&html, "https://ex.example/");
        assert!(e.links.len() <= MAX_LINKS);
    }

    #[test]
    fn an_app_shell_is_flagged_thin() {
        let shell = r#"<html><head><title>App</title></head>
            <body><div id="root"></div><script src="/app.js"></script></body></html>"#;
        let e = extract(shell, "https://app.example/");
        assert!(e.is_thin, "a mount point with no text is a shell");
        assert!(
            e.markdown.trim().is_empty(),
            "the title must not leak in: {:?}",
            e.markdown
        );
    }

    #[test]
    fn a_static_page_with_prose_is_not_thin() {
        let e = extract(ARTICLE, "https://doc.example/ownership");
        assert!(!e.is_thin);
    }

    #[test]
    fn a_link_directory_is_not_a_shell() {
        // Mostly links, short text, but no app mount point: a real page a caller
        // can use, and escalating it to a browser would be a wasted tier.
        let mut html = String::from("<html><body><ul>");
        for i in 0..30 {
            html.push_str(&format!("<li><a href=\"/p{i}\">Post {i}</a></li>"));
        }
        html.push_str("</ul></body></html>");
        let e = extract(&html, "https://blog.example/");
        assert!(!e.is_thin, "a link list has no mount point");
    }

    /// The spec's structural claim: navigation must not dominate the body.
    #[test]
    fn boilerplate_does_not_dominate_the_body() {
        let mut html = String::from("<html><body><nav>");
        for i in 0..200 {
            html.push_str(&format!("<a href=\"/n{i}\">nav {i}</a>"));
        }
        html.push_str("</nav><article><p>");
        for _ in 0..40 {
            html.push_str("This is the actual article body with real prose in it. ");
        }
        html.push_str("</p></article></body></html>");

        let e = extract(&html, "https://ex.example/");
        assert!(e.markdown.contains("actual article body"));
    }
}
