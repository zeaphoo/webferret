//! Extraction: one HTML body, five outputs.
//!
//! A fetch produces a title, a markdown body, metadata, links and images from a single body, and they
//! must agree about what the page said. `docs/spec/extract.md` is the written form.
//!
//! # How many parses, exactly
//!
//! Three, and this module used to open with the claim that it was one — a claim that reads well and
//! was false:
//!
//! 1. the **document**, for the title, metadata, images, the shell marker and the fallback body;
//! 2. inside the **readability pass**, which parses the body because that is its input;
//! 3. the **extracted article**, because readability hands back HTML and the links a caller may
//!    follow are the ones inside it.
//!
//! The third parse is load-bearing rather than redundant: the capture says the link list comes from
//! the article, not the document (eleven links against twenty-seven, and a crawl that followed
//! `/about` instead of the chapter's own "previous" link).
//!
//! Readability comes from `dom_smoothie` and markdown rendering from `htmd`. Neither is the
//! reference's stack, so the *structure* of the output is contract and the prose is not. The
//! limit is recorded in `docs/spec/extract.md`.

use std::collections::HashSet;
use std::sync::OnceLock;

use ferret_core::types::fetch::PageMetadata;
use scraper::{Html, Selector};
use sha2::{Digest, Sha256};

/// Caps on auxiliary output. A documentation page can carry thousands of links; returning all of
/// them buries the body that was actually asked for.
pub const MAX_LINKS: usize = 200;
pub const MAX_IMAGES: usize = 100;

/// Below this many characters of prose, a page with a mount point is a shell.
const THIN_PROSE_CHARS: usize = 200;

/// Everything one body produced.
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
    /// Both halves are needed: a link directory is also mostly link markup but has no mount point,
    /// and a marketing page has many scripts but nothing to mount into.
    pub is_thin: bool,
    /// Which pass produced `markdown`: absent for the generic readability pass, `site:<name>` when a
    /// site extractor did (`site:github`, `site:stackexchange`, `site:mdn`, …).
    pub extractor: Option<String>,
}

/// The `<meta>` keys this module reads. A closed set, so the selectors are built once and a typo in
/// an attribute name is a compile error rather than a field that silently never appears.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Meta {
    OgTitle,
    Description,
    OgDescription,
    Author,
    ArticleAuthor,
    ArticlePublished,
    Date,
    DatePublished,
    ContentLanguage,
    OgImage,
    OgType,
}

impl Meta {
    const ALL: [Meta; 11] = [
        Meta::OgTitle,
        Meta::Description,
        Meta::OgDescription,
        Meta::Author,
        Meta::ArticleAuthor,
        Meta::ArticlePublished,
        Meta::Date,
        Meta::DatePublished,
        Meta::ContentLanguage,
        Meta::OgImage,
        Meta::OgType,
    ];

    /// The attribute and value the element is matched on.
    fn key(self) -> (&'static str, &'static str) {
        match self {
            Meta::OgTitle => ("property", "og:title"),
            Meta::Description => ("name", "description"),
            Meta::OgDescription => ("property", "og:description"),
            Meta::Author => ("name", "author"),
            Meta::ArticleAuthor => ("property", "article:author"),
            Meta::ArticlePublished => ("property", "article:published_time"),
            Meta::Date => ("name", "date"),
            Meta::DatePublished => ("itemprop", "datePublished"),
            Meta::ContentLanguage => ("http-equiv", "content-language"),
            Meta::OgImage => ("property", "og:image"),
            Meta::OgType => ("property", "og:type"),
        }
    }
}

/// The selectors that do not depend on their input, compiled once.
struct Selectors {
    body: Selector,
    html: Selector,
    title: Selector,
    h1: Selector,
    links: Selector,
    images: Selector,
    canonical: Selector,
    /// Framework mount points, by id and by attribute.
    mount_points: Vec<Selector>,
    meta: Vec<Selector>,
}

fn selectors() -> &'static Selectors {
    static SELECTORS: OnceLock<Selectors> = OnceLock::new();
    SELECTORS.get_or_init(|| Selectors {
        body: parse_selector("body"),
        html: parse_selector("html"),
        title: parse_selector("title"),
        h1: parse_selector("h1"),
        links: parse_selector("a[href]"),
        images: parse_selector("img[src]"),
        canonical: parse_selector("link[rel='canonical']"),
        mount_points: [
            "#root",
            "#app",
            "#__next",
            "#svelte",
            "[data-reactroot]",
            "[ng-version]",
            "[data-server-rendered]",
        ]
        .into_iter()
        .map(parse_selector)
        .collect(),
        meta: Meta::ALL
            .iter()
            .map(|meta| {
                let (attribute, value) = meta.key();
                parse_selector(&format!("meta[{attribute}='{value}']"))
            })
            .collect(),
    })
}

fn parse_selector(source: &str) -> Selector {
    Selector::parse(source).unwrap_or_else(|_| panic!("selector {source:?} does not parse"))
}

/// Extract everything from one HTML body.
///
/// `base_url` makes relative references absolute: a link the caller cannot follow is not a link.
pub fn extract(html: &str, base_url: &str) -> Extracted {
    let doc = Html::parse_document(html);

    // The title is computed once and reused in the metadata, which used to compute it a second time.
    let generic_title = extract_title(&doc);
    let metadata = extract_metadata(&doc, base_url, generic_title.clone());

    // A site shape is tried first, and only a hit is used: host, path and markup have to agree, and a
    // refusal (a block page, a redesign) leaves the page on the generic path below. `docs/spec/
    // site-extractors.md` is the contract.
    if let crate::site::Outcome::Hit(page) = crate::site::extract(html, base_url) {
        let scoped = Html::parse_document(&page.content_html);
        let mut links: Vec<String> = Vec::new();
        let mut images: Vec<String> = Vec::new();
        if !page.content_html.trim().is_empty() {
            collect_links(&scoped, base_url, &mut links);
            collect_images(&scoped, base_url, &mut images);
        }
        let text_length: usize = page.markdown.split_whitespace().map(str::len).sum();
        return Extracted {
            content_hash: sha256_hex(page.markdown.as_bytes()),
            metadata,
            text_length,
            // A site shape has already decided what the page's content is, so the mount-point marker
            // — which lives in the chrome that was discarded — is no longer evidence of a shell. What
            // remains is the plain case: a shape that produced almost no prose.
            is_thin: text_length < THIN_PROSE_CHARS,
            markdown: page.markdown,
            title: if page.title.trim().is_empty() {
                generic_title
            } else {
                page.title
            },
            links,
            images,
            extractor: Some(format!("site:{}", page.extractor)),
        };
    }

    let article_html = readability_content(html, base_url);
    let markdown = render_markdown(&article_html)
        // The fallback is the body, never the document: rendering the document makes `<title>` the
        // whole body of a shell page, which then reads as "some content" and hides that nothing
        // rendered.
        .or_else(|| render_markdown(&body_inner_html(&doc)))
        .unwrap_or_default();
    let text_length: usize = markdown.split_whitespace().map(str::len).sum();
    let is_thin = text_length < THIN_PROSE_CHARS && has_app_shell_marker(&doc, html);

    let mut links: Vec<String> = Vec::new();
    collect_links(&Html::parse_document(&article_html), base_url, &mut links);
    if links.is_empty() {
        // Readability found no article: the document's links are better than none.
        collect_links(&doc, base_url, &mut links);
    }
    let mut images: Vec<String> = Vec::new();
    collect_images(&doc, base_url, &mut images);

    Extracted {
        content_hash: sha256_hex(markdown.as_bytes()),
        metadata,
        text_length,
        is_thin,
        markdown,
        title: generic_title,
        links,
        images,
        extractor: None,
    }
}

/// The inner HTML of `<body>`, or an empty string when there is none.
fn body_inner_html(doc: &Html) -> String {
    doc.select(&selectors().body)
        .next()
        .map(|body| body.inner_html())
        .unwrap_or_default()
}

/// Does the page carry a JavaScript mount point?
///
/// The DOM decides: an element with a framework's id or attribute. Two further markers only ever
/// appear in script *text* — a serialised Next.js payload and a Nuxt global — so those are looked for
/// in the HTML. This is not a substring search over the whole document: `id="root"` inside a code
/// sample is not a mount point.
fn has_app_shell_marker(doc: &Html, html: &str) -> bool {
    let mounted = selectors()
        .mount_points
        .iter()
        .any(|selector| doc.select(selector).next().is_some());
    mounted || html.contains("__NEXT_DATA__") || html.contains("window.__NUXT__")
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

pub(crate) fn render_markdown(html: &str) -> Option<String> {
    if html.trim().is_empty() {
        return None;
    }
    let markdown = htmd::convert(html).ok()?;
    // Collapse the runs of blank lines the readability pass and the converter both emit.
    let mut out = String::with_capacity(markdown.len());
    let mut blank = 0;
    for line in markdown.lines() {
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

/// `og:title`, then `<title>`, then the first `<h1>`.
fn extract_title(doc: &Html) -> String {
    if let Some(content) = meta_content(doc, Meta::OgTitle) {
        return content;
    }
    first_text(doc, &selectors().title)
        .or_else(|| first_text(doc, &selectors().h1))
        .unwrap_or_default()
}

/// The trimmed text of the first match, or `None` when it is absent or blank.
fn first_text(doc: &Html, selector: &Selector) -> Option<String> {
    let text = doc.select(selector).next()?.text().collect::<String>();
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn extract_metadata(doc: &Html, base_url: &str, title: String) -> PageMetadata {
    PageMetadata {
        title: non_empty(title),
        description: first_meta(doc, &[Meta::Description, Meta::OgDescription]),
        author: first_meta(doc, &[Meta::Author, Meta::ArticleAuthor]),
        date: first_meta(
            doc,
            &[Meta::ArticlePublished, Meta::Date, Meta::DatePublished],
        ),
        language: extract_language(doc),
        og_image: meta_content(doc, Meta::OgImage).map(|image| absolutise(&image, base_url)),
        og_type: meta_content(doc, Meta::OgType),
        canonical_url: canonical(doc, base_url),
        section_matched: None,
    }
}

/// The first non-blank value in a fallback chain.
fn first_meta(doc: &Html, chain: &[Meta]) -> Option<String> {
    chain.iter().find_map(|meta| meta_content(doc, *meta))
}

fn non_empty(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
}

fn meta_content(doc: &Html, meta: Meta) -> Option<String> {
    let selector = &selectors().meta[meta as usize];
    doc.select(selector)
        .next()
        .and_then(|element| element.value().attr("content"))
        .map(|content| content.trim().to_string())
        .filter(|content| !content.is_empty())
}

/// `<html lang>`, then the HTTP-equiv form.
fn extract_language(doc: &Html) -> Option<String> {
    let attribute = doc
        .select(&selectors().html)
        .next()
        .and_then(|html| html.value().attr("lang"))
        .map(str::trim)
        .filter(|lang| !lang.is_empty());
    attribute
        .map(str::to_string)
        .or_else(|| meta_content(doc, Meta::ContentLanguage))
}

fn canonical(doc: &Html, base_url: &str) -> Option<String> {
    doc.select(&selectors().canonical)
        .next()
        .and_then(|link| link.value().attr("href"))
        .map(|href| absolutise(href, base_url))
        .filter(|url| !url.is_empty())
}

/// Every link, in document order.
///
/// Order is not cosmetic: these are the links a reader meets in sequence, and a crawler that visits a
/// sorted list visits a different site.
///
/// In-page anchors are kept — `#listing-4-1` absolutises onto its own page, and the capture reports
/// it; dropping it changed a counted total from eleven to ten.
fn collect_links(doc: &Html, base_url: &str, out: &mut Vec<String>) {
    let mut seen: HashSet<String> = HashSet::new();
    for element in doc.select(&selectors().links) {
        if out.len() >= MAX_LINKS {
            break;
        }
        let Some(href) = element.value().attr("href") else {
            continue;
        };
        let href = href.trim();
        if href.is_empty() || href.starts_with("javascript:") {
            continue;
        }
        let absolute = absolutise(href, base_url);
        if is_web_url(&absolute) && seen.insert(absolute.clone()) {
            out.push(absolute);
        }
    }
}

/// Every image, in document order, without the `data:` inlines.
fn collect_images(doc: &Html, base_url: &str, out: &mut Vec<String>) {
    let mut seen: HashSet<String> = HashSet::new();
    for element in doc.select(&selectors().images) {
        if out.len() >= MAX_IMAGES {
            break;
        }
        let Some(src) = element.value().attr("src") else {
            continue;
        };
        let src = src.trim();
        if src.is_empty() || src.starts_with("data:") {
            continue;
        }
        let absolute = absolutise(src, base_url);
        if is_web_url(&absolute) && seen.insert(absolute.clone()) {
            out.push(absolute);
        }
    }
}

fn is_web_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Resolve a possibly-relative reference against the page URL.
fn absolutise(reference: &str, base_url: &str) -> String {
    let reference = reference.trim();
    if is_web_url(reference) {
        return reference.to_string();
    }
    if let Some(rest) = reference.strip_prefix("//") {
        return format!("https://{rest}");
    }
    match url::Url::parse(base_url).and_then(|base| base.join(reference)) {
        Ok(url) => url.to_string(),
        // An unjoinable reference is kept as it was rather than dropped: the caller can decide.
        Err(_) => reference.to_string(),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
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
        let extracted = extract(ARTICLE, "https://doc.example/ownership");
        assert!(!extracted.markdown.trim().is_empty());
        assert!(extracted.markdown.contains("Ownership"));
        assert!(extracted.title.contains("Understanding Ownership"));
    }

    #[test]
    fn relative_links_and_images_become_absolute() {
        let extracted = extract(ARTICLE, "https://doc.example/ownership");
        assert!(
            extracted
                .links
                .iter()
                .any(|link| link == "https://doc.example/start")
        );
        assert!(
            extracted
                .images
                .iter()
                .any(|image| image == "https://doc.example/images/diagram.png")
        );
        for link in &extracted.links {
            assert!(link.starts_with("http"), "not absolute: {link}");
        }
    }

    #[test]
    fn metadata_is_read_from_the_head() {
        let extracted = extract(ARTICLE, "https://doc.example/ownership");
        let metadata = &extracted.metadata;
        assert_eq!(
            metadata.description.as_deref(),
            Some("A chapter about memory.")
        );
        assert_eq!(metadata.author.as_deref(), Some("The Rust Team"));
        assert_eq!(metadata.og_type.as_deref(), Some("article"));
        assert_eq!(metadata.language.as_deref(), Some("en"));
        assert_eq!(
            metadata.canonical_url.as_deref(),
            Some("https://doc.example/ownership")
        );
        assert_eq!(
            metadata.og_image.as_deref(),
            Some("https://doc.example/img/cover.png")
        );
        assert_eq!(metadata.title.as_deref(), Some("Understanding Ownership"));
    }

    #[test]
    fn a_metadata_fallback_chain_is_followed() {
        // Only the second link of the description chain is present.
        let html = r#"<html><head>
            <meta property="og:description" content="From og.">
            <meta name="date" content="2026-01-02">
        </head><body><p>text</p></body></html>"#;
        let extracted = extract(html, "https://ex.example/");
        assert_eq!(extracted.metadata.description.as_deref(), Some("From og."));
        assert_eq!(extracted.metadata.date.as_deref(), Some("2026-01-02"));
        assert_eq!(
            extracted.metadata.author, None,
            "absent is absent, not empty"
        );
    }

    #[test]
    fn a_blank_meta_content_is_not_a_value() {
        let html =
            r#"<html><head><meta name="author" content="   "></head><body><p>x</p></body></html>"#;
        assert_eq!(extract(html, "https://ex.example/").metadata.author, None);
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
        let extracted = extract(shell, "https://app.example/");
        assert!(
            extracted.markdown.trim().is_empty(),
            "got: {:?}",
            extracted.markdown
        );
        assert_eq!(extracted.text_length, 0);
    }

    /// `javascript:` is not a link. An in-page anchor IS one: it absolutises onto its own page, which
    /// is what the capture shows the reference reporting (`#listing-4-1`).
    #[test]
    fn javascript_links_are_skipped_and_anchors_are_kept() {
        let html =
            r##"<a href="#top">top</a><a href="javascript:void(0)">x</a><a href="/real">real</a>"##;
        let extracted = extract(html, "https://ex.example/p");
        assert_eq!(
            extracted.links,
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
        let extracted = extract(html, "https://ex.example/p");
        assert_eq!(
            extracted.images,
            vec!["https://ex.example/a.png".to_string()]
        );
    }

    /// Document order, not sorted: a capture whose images begin `page-`, `layout-`, `blog-`,
    /// `blog-` is evidence, because sorted order would put the two `blog-` entries first.
    #[test]
    fn images_keep_document_order() {
        let html = r#"<img src="/page.png"><img src="/layout.png"><img src="/blog-a.png"><img src="/page.png">"#;
        let extracted = extract(html, "https://ex.example/p");
        assert_eq!(
            extracted.images,
            vec![
                "https://ex.example/page.png".to_string(),
                "https://ex.example/layout.png".to_string(),
                "https://ex.example/blog-a.png".to_string(),
            ],
            "document order, deduplicated"
        );
    }

    #[test]
    fn auxiliary_arrays_are_capped() {
        let mut html = String::from("<html><body>");
        for i in 0..(MAX_LINKS + 50) {
            html.push_str(&format!("<a href=\"/l{i}\">l</a>"));
        }
        html.push_str("</body></html>");
        let extracted = extract(&html, "https://ex.example/");
        assert!(extracted.links.len() <= MAX_LINKS);
    }

    #[test]
    fn an_app_shell_is_flagged_thin() {
        let shell = r#"<html><head><title>App</title></head>
            <body><div id="root"></div><script src="/app.js"></script></body></html>"#;
        let extracted = extract(shell, "https://app.example/");
        assert!(extracted.is_thin, "a mount point with no text is a shell");
        assert!(
            extracted.markdown.trim().is_empty(),
            "the title must not leak in: {:?}",
            extracted.markdown
        );
    }

    #[test]
    fn a_mount_point_inside_a_code_sample_is_not_a_shell() {
        let html = r#"<html><body><article><p>How to mount:</p>
            <pre><code>&lt;div id="root"&gt;&lt;/div&gt;</code></pre>
            </article></body></html>"#;
        let extracted = extract(html, "https://docs.example/");
        assert!(
            !extracted.is_thin,
            "the marker is text in a code sample, not an element"
        );
    }

    #[test]
    fn a_static_page_with_prose_is_not_thin() {
        assert!(!extract(ARTICLE, "https://doc.example/ownership").is_thin);
    }

    #[test]
    fn a_link_directory_is_not_a_shell() {
        // Mostly links, short text, but no app mount point: a real page a caller can use, and
        // escalating it to a browser would be a wasted tier.
        let mut html = String::from("<html><body><ul>");
        for i in 0..30 {
            html.push_str(&format!("<li><a href=\"/p{i}\">Post {i}</a></li>"));
        }
        html.push_str("</ul></body></html>");
        let extracted = extract(&html, "https://blog.example/");
        assert!(!extracted.is_thin, "a link list has no mount point");
    }

    /// Navigation must not dominate the body.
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

        let extracted = extract(&html, "https://ex.example/");
        assert!(extracted.markdown.contains("actual article body"));
    }

    #[test]
    fn a_reference_resolves_against_the_page_url() {
        assert_eq!(
            absolutise("//cdn.example/a.png", "https://ex.example/"),
            "https://cdn.example/a.png",
            "protocol-relative takes the https form"
        );
        assert_eq!(
            absolutise("a.png", "https://ex.example/dir/p"),
            "https://ex.example/dir/a.png"
        );
        assert_eq!(
            absolutise("two words", "https://ex.example/dir/p"),
            "https://ex.example/dir/two%20words",
            "a space is encoded, which is a resolution rather than a failure"
        );
        assert_eq!(
            absolutise("https://other.example/a", "https://ex.example/"),
            "https://other.example/a"
        );
    }
}
