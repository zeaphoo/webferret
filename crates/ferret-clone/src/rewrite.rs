//! The HTML transform: resolve and rewrite references, strip executable content, inject the CSP.
//!
//! One `lol_html` pass handles the tree; a small post-pass rewrites `<style>` bodies, because a
//! streaming text handler can see a stylesheet split across chunks. The sink decides whether a URL
//! becomes a local relative path or stays an absolute live URL; this module never guesses where an
//! asset will live.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::LazyLock;

use lol_html::html_content::Element;
use lol_html::{RewriteStrSettings, element, rewrite_str};
use regex::{Captures, Regex};
use url::Url;

use crate::sanitize::{
    SanitizeReport, csp_meta, is_conditional_comment, is_dead_link, is_javascript_url,
    link_rel_downloadable,
};
use crate::urlmap::UrlMap;

/// Whether a reference is a navigable page or a downloadable asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceKind {
    /// An HTML document.
    Page,
    /// A stylesheet, image, font, or other file.
    Asset,
}

/// The caller's decision for one reference. `None` means "leave it on the live web".
pub type Sink<'a> = dyn FnMut(&Url, ReferenceKind) -> Option<String> + 'a;

/// Options for one rewrite.
#[derive(Debug, Clone, Copy, Default)]
pub struct RewriteOptions {
    /// Unwrap `<noscript>` content instead of removing it. Off by default.
    pub keep_noscript: bool,
}

/// What one rewrite discovered and removed.
#[derive(Debug, Clone)]
pub struct RewriteOutcome {
    /// The transformed HTML.
    pub html: String,
    /// Removal counts.
    pub report: SanitizeReport,
    /// Page URLs offered to the sink, in document order.
    pub pages: Vec<Url>,
    /// Asset URLs offered to the sink, in document order.
    pub assets: Vec<Url>,
}

/// Why a rewrite could not finish.
#[derive(Debug, thiserror::Error)]
pub enum RewriteError {
    /// `lol_html` rejected the input or a handler failed.
    #[error("could not rewrite the page: {0}")]
    Html(String),
}

struct Context {
    base: Url,
    sink: Box<Sink<'static>>,
    report: SanitizeReport,
    pages: Vec<Url>,
    assets: Vec<Url>,
    keep_noscript: bool,
}

/// Rewrite `html`, resolving relative references against `base`, and hand every rewriteable
/// reference to `sink`.
pub fn rewrite<F>(
    html: &str,
    base: &Url,
    options: &RewriteOptions,
    sink: F,
) -> Result<RewriteOutcome, RewriteError>
where
    F: FnMut(&Url, ReferenceKind) -> Option<String> + 'static,
{
    let context = Rc::new(RefCell::new(Context {
        base: base.clone(),
        sink: Box::new(sink),
        report: SanitizeReport::default(),
        pages: Vec::new(),
        assets: Vec::new(),
        keep_noscript: options.keep_noscript,
    }));

    let c = Rc::clone(&context);
    let settings = RewriteStrSettings {
        element_content_handlers: vec![
            element!("base", move |el| {
                remove_base(el, &c);
                Ok(())
            }),
            element!("script", {
                let c = Rc::clone(&context);
                move |el| {
                    el.remove();
                    c.borrow_mut().report.scripts += 1;
                    Ok(())
                }
            }),
            element!("noscript", {
                let c = Rc::clone(&context);
                move |el| {
                    if !c.borrow().keep_noscript {
                        el.remove();
                    }
                    Ok(())
                }
            }),
            element!("meta", {
                let c = Rc::clone(&context);
                move |el| {
                    handle_meta(el, &c);
                    Ok(())
                }
            }),
            element!("link", {
                let c = Rc::clone(&context);
                move |el| {
                    handle_link(el, &c);
                    Ok(())
                }
            }),
            element!("a, area", {
                let c = Rc::clone(&context);
                move |el| {
                    rewrite_attr(el, "href", ReferenceKind::Page, true, &c);
                    Ok(())
                }
            }),
            element!("iframe, frame", {
                let c = Rc::clone(&context);
                move |el| {
                    rewrite_attr(el, "src", ReferenceKind::Page, true, &c);
                    Ok(())
                }
            }),
            element!("img, source", {
                let c = Rc::clone(&context);
                move |el| {
                    rewrite_attr(el, "src", ReferenceKind::Asset, false, &c);
                    rewrite_srcset(el, &c);
                    Ok(())
                }
            }),
            element!("video", {
                let c = Rc::clone(&context);
                move |el| {
                    rewrite_attr(el, "src", ReferenceKind::Asset, false, &c);
                    rewrite_attr(el, "poster", ReferenceKind::Asset, false, &c);
                    Ok(())
                }
            }),
            element!("audio, track, embed", {
                let c = Rc::clone(&context);
                move |el| {
                    rewrite_attr(el, "src", ReferenceKind::Asset, false, &c);
                    Ok(())
                }
            }),
            element!("object", {
                let c = Rc::clone(&context);
                move |el| {
                    rewrite_attr(el, "data", ReferenceKind::Asset, false, &c);
                    Ok(())
                }
            }),
            element!("*", {
                let c = Rc::clone(&context);
                move |el| {
                    scrub(el, &c);
                    Ok(())
                }
            }),
        ],
        ..RewriteStrSettings::new()
    };

    let html =
        rewrite_str(html, settings).map_err(|error| RewriteError::Html(error.to_string()))?;

    let context = Rc::try_unwrap(context)
        .map_err(|_| RewriteError::Html("a rewrite handler outlived the rewrite".to_string()))?
        .into_inner();
    let Context {
        base,
        mut sink,
        mut report,
        pages,
        assets,
        ..
    } = context;

    let (html, removed_comments) = remove_conditional_comments(&html);
    report.conditional_comments += removed_comments;
    let mut css_sink = |url: &Url| sink(url, ReferenceKind::Asset);
    let html = rewrite_style_blocks(&html, &base, &mut css_sink);
    let html = inject_csp(&html);

    Ok(RewriteOutcome {
        html,
        report,
        pages,
        assets,
    })
}

fn remove_base(element: &mut Element<'_, '_>, context: &Rc<RefCell<Context>>) {
    if let Some(href) = element.get_attribute("href") {
        let base = context.borrow().base.clone();
        if let Some(url) = resolve(&base, &href) {
            context.borrow_mut().base = url;
        }
    }
    element.remove();
    context.borrow_mut().report.base_hrefs += 1;
}

fn handle_meta(element: &mut Element<'_, '_>, context: &Rc<RefCell<Context>>) {
    let http_equiv = element.get_attribute("http-equiv").unwrap_or_default();
    if http_equiv.eq_ignore_ascii_case("refresh") {
        element.remove();
        context.borrow_mut().report.meta_refresh += 1;
        return;
    }
    if http_equiv.eq_ignore_ascii_case("content-security-policy") {
        element.remove();
        context.borrow_mut().report.old_csp += 1;
    }
}

fn handle_link(element: &mut Element<'_, '_>, context: &Rc<RefCell<Context>>) {
    let rel = element.get_attribute("rel").unwrap_or_default();
    let as_value = element.get_attribute("as");
    let href = element.get_attribute("href");
    if is_dead_link(&rel, as_value.as_deref(), href.as_deref()) {
        element.remove();
        context.borrow_mut().report.dead_links += 1;
        return;
    }
    if link_rel_downloadable(&rel) {
        rewrite_attr(element, "href", ReferenceKind::Asset, false, context);
    }
}

fn rewrite_attr(
    element: &mut Element<'_, '_>,
    name: &str,
    preferred: ReferenceKind,
    auto_page: bool,
    context: &Rc<RefCell<Context>>,
) {
    let Some(raw) = element.get_attribute(name) else {
        return;
    };
    let base = context.borrow().base.clone();
    let Some(url) = resolve(&base, &raw) else {
        return;
    };
    let kind = if auto_page && preferred == ReferenceKind::Page && UrlMap::likely_page(&url) {
        ReferenceKind::Page
    } else if auto_page && preferred == ReferenceKind::Page {
        ReferenceKind::Asset
    } else {
        preferred
    };

    let value = {
        let mut context = context.borrow_mut();
        let local = (context.sink)(&url, kind);
        match kind {
            ReferenceKind::Page => context.pages.push(url.clone()),
            ReferenceKind::Asset => context.assets.push(url.clone()),
        }
        local.unwrap_or_else(|| url.to_string())
    };
    let _ = element.set_attribute(name, &value);
}

fn rewrite_srcset(element: &mut Element<'_, '_>, context: &Rc<RefCell<Context>>) {
    let Some(value) = element.get_attribute("srcset") else {
        return;
    };
    let base = context.borrow().base.clone();
    let mut candidates = Vec::new();
    for candidate in value.split(',') {
        let mut fields = candidate.split_whitespace();
        let Some(raw) = fields.next() else {
            continue;
        };
        let descriptor = fields.collect::<Vec<_>>().join(" ");
        let Some(url) = resolve(&base, raw) else {
            candidates.push(candidate.trim().to_string());
            continue;
        };
        let local = {
            let mut context = context.borrow_mut();
            let local = (context.sink)(&url, ReferenceKind::Asset);
            context.assets.push(url.clone());
            local.unwrap_or_else(|| url.to_string())
        };
        if descriptor.is_empty() {
            candidates.push(local);
        } else {
            candidates.push(format!("{local} {descriptor}"));
        }
    }
    let _ = element.set_attribute("srcset", &candidates.join(", "));
}

fn scrub(element: &mut Element<'_, '_>, context: &Rc<RefCell<Context>>) {
    let names: Vec<String> = element
        .attributes()
        .iter()
        .map(|attribute| attribute.name())
        .collect();
    let mut handlers = 0;
    for name in &names {
        if name.starts_with("on") {
            element.remove_attribute(name);
            handlers += 1;
        }
    }

    let mut javascript_urls = 0;
    for name in [
        "href",
        "src",
        "action",
        "formaction",
        "poster",
        "data",
        "background",
        "xlink:href",
    ] {
        if let Some(value) = element.get_attribute(name)
            && is_javascript_url(&value)
        {
            javascript_urls += 1;
            if name == "href" {
                let _ = element.set_attribute("href", "#");
            } else {
                element.remove_attribute(name);
            }
        }
    }

    if let Some(style) = element.get_attribute("style") {
        let base = context.borrow().base.clone();
        let rewritten = {
            let mut context = context.borrow_mut();
            let mut sink = |url: &Url| (context.sink)(url, ReferenceKind::Asset);
            rewrite_css(&style, &base, &mut sink)
        };
        let _ = element.set_attribute("style", &rewritten);
    }

    let mut context = context.borrow_mut();
    context.report.handlers += handlers;
    context.report.javascript_urls += javascript_urls;
}

fn resolve(base: &Url, raw: &str) -> Option<Url> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('#') {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    if [
        "javascript:",
        "mailto:",
        "tel:",
        "data:",
        "blob:",
        "about:",
        "ftp:",
        "sms:",
    ]
    .iter()
    .any(|bad| lower.starts_with(bad))
    {
        return None;
    }
    let url = base.join(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    Some(url)
}

fn rewrite_css(css: &str, base: &Url, sink: &mut dyn FnMut(&Url) -> Option<String>) -> String {
    static IMPORT_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)@import\s+(?:"([^"]*)"|'([^']*)')"#).expect("a valid regex")
    });
    static URL_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)url\(\s*(?:"([^"]*)"|'([^']*)'|([^)'"]*))\s*\)"#).expect("a valid regex")
    });

    let after_import = IMPORT_RE.replace_all(css, |captures: &Captures<'_>| {
        let Some(raw) = first_capture(captures) else {
            return captures[0].to_string();
        };
        match resolve(base, raw) {
            Some(url) => {
                let local = sink(&url).unwrap_or_else(|| url.to_string());
                format!("@import \"{local}\"")
            }
            None => captures[0].to_string(),
        }
    });

    URL_RE
        .replace_all(&after_import, |captures: &Captures<'_>| {
            let Some(raw) = first_capture(captures) else {
                return captures[0].to_string();
            };
            match resolve(base, raw) {
                Some(url) => {
                    let local = sink(&url).unwrap_or_else(|| url.to_string());
                    format!("url(\"{local}\")")
                }
                None => captures[0].to_string(),
            }
        })
        .into_owned()
}

fn first_capture<'a>(captures: &'a Captures<'a>) -> Option<&'a str> {
    (1..captures.len()).find_map(|index| captures.get(index).map(|m| m.as_str()))
}

fn rewrite_style_blocks(
    html: &str,
    base: &Url,
    sink: &mut dyn FnMut(&Url) -> Option<String>,
) -> String {
    static STYLE_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)(<style\b[^>]*>)(.*?)(</style>)").expect("a valid regex")
    });

    STYLE_RE
        .replace_all(html, |captures: &Captures<'_>| {
            let css = rewrite_css(&captures[2], base, sink);
            format!("{}{}{}", &captures[1], css, &captures[3])
        })
        .into_owned()
}

fn remove_conditional_comments(html: &str) -> (String, usize) {
    static COMMENT_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<!--(.*?)-->").expect("a valid regex"));

    let mut removed = 0;
    let out = COMMENT_RE
        .replace_all(html, |captures: &Captures<'_>| {
            if is_conditional_comment(&captures[1]) {
                removed += 1;
                String::new()
            } else {
                captures[0].to_string()
            }
        })
        .into_owned();
    (out, removed)
}

fn inject_csp(html: &str) -> String {
    let meta = csp_meta();
    let lower = html.to_ascii_lowercase();
    if let Some(start) = lower.find("<head")
        && let Some(end) = lower[start..].find('>')
    {
        let at = start + end + 1;
        return format!("{}{}{}", &html[..at], meta, &html[at..]);
    }
    if let Some(start) = lower.find("<html")
        && let Some(end) = lower[start..].find('>')
    {
        let at = start + end + 1;
        return format!("{}<head>{meta}</head>{}", &html[..at], &html[at..]);
    }
    format!("{meta}{html}")
}

/// Rewrite a standalone stylesheet (a downloaded `.css` asset).
pub fn rewrite_stylesheet(
    css: &str,
    base: &Url,
    mut sink: impl FnMut(&Url, ReferenceKind) -> Option<String>,
) -> String {
    let mut adapter = |url: &Url| sink(url, ReferenceKind::Asset);
    rewrite_css(css, base, &mut adapter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::urlmap::Scope;

    fn map() -> UrlMap {
        UrlMap::new(
            UrlMap::parse_seed("https://example.com/").expect("seed"),
            "_ferret",
            Scope::default(),
        )
    }

    fn local_sink(map: UrlMap) -> impl FnMut(&Url, ReferenceKind) -> Option<String> + 'static {
        move |url, kind| {
            if !map.in_scope(url) {
                return None;
            }
            let path = match kind {
                ReferenceKind::Page => map.page_path(url),
                ReferenceKind::Asset => map.asset_path(url),
            }
            .ok()?;
            Some(format!("/{}", path.display()))
        }
    }

    fn run(html: &str) -> RewriteOutcome {
        rewrite(
            html,
            &Url::parse("https://example.com/docs/start").expect("base"),
            &RewriteOptions::default(),
            local_sink(map()),
        )
        .expect("rewrite")
    }

    #[test]
    fn an_in_scope_link_becomes_a_local_path() {
        let out = run(r#"<a href="../guide">guide</a>"#);
        assert!(
            out.html.contains("href=\"/guide/index.html\""),
            "{}",
            out.html
        );
    }

    #[test]
    fn an_external_link_stays_absolute() {
        let out = run(r#"<a href="https://other.com/x">x</a>"#);
        assert!(out.html.contains("https://other.com/x"), "{}", out.html);
    }

    #[test]
    fn a_base_href_changes_resolution_and_is_removed() {
        let out = run(r#"<head><base href="/docs/"></head><a href="next">x</a>"#);
        assert!(!out.html.contains("<base"), "{}", out.html);
        assert!(out.html.contains("/docs/next/index.html"), "{}", out.html);
        assert_eq!(out.report.base_hrefs, 1);
    }

    #[test]
    fn no_script_survives() {
        let out = run(r#"<script>alert(1)</script><p onclick="x()">ok</p>"#);
        assert!(!out.html.contains("<script"), "{}", out.html);
        assert!(!out.html.contains("onclick"), "{}", out.html);
        assert_eq!(out.report.scripts, 1);
        assert_eq!(out.report.handlers, 1);
    }

    #[test]
    fn a_javascript_href_is_neutralised() {
        let out = run(r#"<a href="javascript:void(0)">x</a><img src="javascript:x">"#);
        assert!(out.html.contains("href=\"#\""), "{}", out.html);
        assert!(!out.html.contains("javascript:"), "{}", out.html);
        assert!(out.report.javascript_urls >= 2);
    }

    #[test]
    fn a_meta_refresh_is_removed() {
        let out = run(r#"<meta http-equiv="refresh" content="0;url=/x">"#);
        assert!(
            !out.html.to_ascii_lowercase().contains("refresh"),
            "{}",
            out.html
        );
        assert_eq!(out.report.meta_refresh, 1);
    }

    #[test]
    fn a_conditional_comment_is_removed() {
        let out = run(r#"<!--[if lt IE 9]><script src="x.js"></script><![endif]--><p>x</p>"#);
        assert!(!out.html.contains("[if"), "{}", out.html);
        assert_eq!(out.report.conditional_comments, 1);
    }

    #[test]
    fn srcset_keeps_its_descriptors() {
        let out = run(r#"<img srcset="/a.png 1x, /b.png 2x">"#);
        assert!(out.html.contains("1x"), "{}", out.html);
        assert!(out.html.contains("2x"), "{}", out.html);
        assert!(
            out.html.contains("_ferret/example.com/a.png"),
            "{}",
            out.html
        );
    }

    #[test]
    fn a_nested_page_links_to_a_root_asset() {
        let out = rewrite(
            r#"<img src="/logo.png">"#,
            &Url::parse("https://example.com/docs/start/index.html").expect("base"),
            &RewriteOptions::default(),
            |url, _| {
                let map = map();
                map.asset_path(url)
                    .ok()
                    .map(|path| map.relative(std::path::Path::new("docs/start/index.html"), &path))
            },
        )
        .expect("rewrite");
        assert!(
            out.html.contains("../../_ferret/example.com/logo.png"),
            "{}",
            out.html
        );
    }

    #[test]
    fn css_urls_are_rewritten_and_data_urls_are_left_alone() {
        let out = run(
            r#"<style>body{background:url(/a.png)}@import "/x.css";.x{background:url(data:image/png;base64,xx)}</style>"#,
        );
        assert!(
            out.html.contains("_ferret/example.com/a.png"),
            "{}",
            out.html
        );
        assert!(
            out.html.contains("_ferret/example.com/x.css"),
            "{}",
            out.html
        );
        assert!(
            out.html.contains("data:image/png;base64,xx"),
            "{}",
            out.html
        );
    }

    #[test]
    fn a_stylesheet_split_across_text_chunks_still_rewrites() {
        let out = run(&format!(
            "<style>{}</style>",
            "body{background:url(/a.png)}".repeat(50)
        ));
        assert!(out.html.contains("_ferret/example.com/a.png"));
    }

    #[test]
    fn a_doctype_is_kept() {
        let out = run("<!doctype html><html><head></head><body>x</body></html>");
        assert!(
            out.html.to_ascii_lowercase().contains("<!doctype html>"),
            "{}",
            out.html
        );
    }

    #[test]
    fn the_saved_page_carries_a_csp() {
        let out = run("<html><head></head><body>x</body></html>");
        assert!(out.html.contains("Content-Security-Policy"), "{}", out.html);
        assert!(out.html.contains("script-src 'none'"), "{}", out.html);
    }

    #[test]
    fn a_dead_hint_is_removed() {
        let out = run(r#"<link rel="preconnect" href="https://cdn.example.com"><p>x</p>"#);
        assert!(!out.html.contains("preconnect"), "{}", out.html);
        assert_eq!(out.report.dead_links, 1);
    }
}
