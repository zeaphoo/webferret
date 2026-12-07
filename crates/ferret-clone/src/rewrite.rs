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
#[derive(Debug, Clone, Default)]
pub struct RewriteOptions {
    /// Unwrap `<noscript>` content instead of removing it. Off by default.
    pub keep_noscript: bool,
    /// Inject a viewport and a small readable-layout stylesheet for legacy sites.
    pub mobile_readable: bool,
    /// Remove known consent/chat/newsletter overlays and release their scroll lock.
    pub remove_overlays: bool,
    /// Extra CSS selectors to hide. They are hidden, not removed, because an arbitrary selector has
    /// no known body-lock cleanup.
    pub hide_selectors: Vec<String>,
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
    mobile_readable: bool,
    remove_overlays: bool,
    hide_selectors: Vec<String>,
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
        mobile_readable: options.mobile_readable,
        remove_overlays: options.remove_overlays,
        hide_selectors: options.hide_selectors.clone(),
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
                    if c.borrow().keep_noscript {
                        el.remove_and_keep_content();
                        c.borrow_mut().report.noscript_unwrapped += 1;
                    } else {
                        el.remove();
                        c.borrow_mut().report.noscript_removed += 1;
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
                    if c.borrow().remove_overlays {
                        if remove_overlay(el, &c) {
                            return Ok(());
                        }
                        release_scroll_lock(el);
                    }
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
        mobile_readable,
        remove_overlays,
        hide_selectors,
        ..
    } = context;

    let (html, removed_comments) = remove_conditional_comments(&html);
    report.conditional_comments += removed_comments;
    let mut css_sink = |url: &Url| sink(url, ReferenceKind::Asset);
    let html = rewrite_style_blocks(&html, &base, &mut css_sink);
    let html = inject_csp(&html);
    let (html, charset_added) = inject_charset(&html);
    report.charset_added = charset_added;
    let (html, mobile_injected) = if mobile_readable {
        inject_mobile(&html)
    } else {
        (html, false)
    };
    report.mobile_injected = mobile_injected;
    let html = if remove_overlays {
        inject_overlay_style(&html, &hide_selectors)
    } else {
        html
    };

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
        return;
    }

    // A page saved as UTF-8 must not keep a declaration for the source encoding. Chrome keeps the
    // source `<meta>` in the DOM, so a page served as ISO-8859-1 would otherwise mojibake offline.
    if let Some(charset) = element.get_attribute("charset")
        && !charset.trim().eq_ignore_ascii_case("utf-8")
    {
        let _ = element.set_attribute("charset", "utf-8");
        context.borrow_mut().report.charset_rewritten += 1;
    }
    if http_equiv.eq_ignore_ascii_case("content-type")
        && let Some(content) = element.get_attribute("content")
    {
        let (rewritten, changed) = rewrite_content_type_charset(&content);
        if changed {
            let _ = element.set_attribute("content", &rewritten);
            context.borrow_mut().report.charset_rewritten += 1;
        }
    }
}

/// Rewrite the `charset=` parameter of a legacy `Content-Type` value, preserving the media type and
/// every other parameter.
fn rewrite_content_type_charset(content: &str) -> (String, bool) {
    let mut parts = Vec::new();
    let mut changed = false;
    for part in content.split(';') {
        if let Some((key, value)) = part.split_once('=')
            && key.trim().eq_ignore_ascii_case("charset")
        {
            let value = value.trim().trim_matches(['"', '\'']);
            if !value.eq_ignore_ascii_case("utf-8") {
                parts.push(" charset=utf-8".to_string());
                changed = true;
                continue;
            }
        }
        parts.push(part.to_string());
    }
    (parts.join(";"), changed)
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

fn remove_overlay(element: &mut Element<'_, '_>, context: &Rc<RefCell<Context>>) -> bool {
    let tag = element.tag_name();
    let id = element.get_attribute("id");
    if tag.eq_ignore_ascii_case("style") && id.as_deref() == Some(crate::consent::STYLE_ID) {
        element.remove();
        return true;
    }
    let is_marked = id.as_deref().is_some_and(crate::consent::is_overlay_id)
        || element
            .get_attribute("class")
            .as_deref()
            .is_some_and(crate::consent::is_overlay_class)
        || element.attributes().iter().any(|attribute| {
            crate::consent::is_overlay_attribute(&attribute.name(), &attribute.value())
        });
    let is_consent_iframe = (tag.eq_ignore_ascii_case("iframe")
        || tag.eq_ignore_ascii_case("frame"))
        && element
            .get_attribute("src")
            .as_deref()
            .is_some_and(crate::consent::is_overlay_url);
    if !is_marked && !is_consent_iframe {
        return false;
    }
    element.remove();
    context.borrow_mut().report.overlays_removed += 1;
    true
}

/// A modal library leaves `overflow:hidden` and an `aria-hidden`/`inert` body behind after its
/// overlay is removed. Without this cleanup the page is unblocked visually but cannot scroll.
fn release_scroll_lock(element: &mut Element<'_, '_>) {
    let tag = element.tag_name();
    if !tag.eq_ignore_ascii_case("body") && !tag.eq_ignore_ascii_case("html") {
        return;
    }
    if element.has_attribute("inert") {
        element.remove_attribute("inert");
    }
    if element
        .get_attribute("aria-hidden")
        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    {
        element.remove_attribute("aria-hidden");
    }
    if let Some(classes) = element.get_attribute("class") {
        let kept: Vec<&str> = classes
            .split_whitespace()
            .filter(|class| {
                !crate::consent::LOCK_CLASSES
                    .iter()
                    .any(|known| class.eq_ignore_ascii_case(known))
            })
            .collect();
        if kept.len() != classes.split_whitespace().count() {
            if kept.is_empty() {
                element.remove_attribute("class");
            } else {
                let _ = element.set_attribute("class", &kept.join(" "));
            }
        }
    }
    if let Some(style) = element.get_attribute("style") {
        let kept: Vec<&str> = style
            .split(';')
            .filter(|declaration| {
                let Some((name, value)) = declaration.split_once(':') else {
                    return true;
                };
                let name = name.trim().to_ascii_lowercase();
                let value = value.trim().to_ascii_lowercase();
                !(matches!(name.as_str(), "overflow" | "overflow-x" | "overflow-y")
                    && value.contains("hidden"))
                    && !(name == "position" && value == "fixed")
            })
            .collect();
        let cleaned = kept.join(";");
        if cleaned.trim().is_empty() {
            element.remove_attribute("style");
        } else {
            let _ = element.set_attribute("style", &cleaned);
        }
    }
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

/// Insert a UTF-8 declaration when the head has none. An existing declaration is rewritten by
/// [`handle_meta`] rather than duplicated.
fn inject_charset(html: &str) -> (String, bool) {
    let lower = html.to_ascii_lowercase();
    let Some(head_start) = lower.find("<head") else {
        return inject_after_html(html, "<meta charset=\"utf-8\">");
    };
    let Some(head_open_end) = lower[head_start..].find('>') else {
        return (html.to_string(), false);
    };
    let content_start = head_start + head_open_end + 1;
    let head_end = lower[content_start..]
        .find("</head>")
        .map(|offset| content_start + offset)
        .unwrap_or(lower.len());
    if lower[content_start..head_end].contains("charset") {
        return (html.to_string(), false);
    }
    let meta = "<meta charset=\"utf-8\">";
    (
        format!(
            "{}{}{}",
            &html[..content_start],
            meta,
            &html[content_start..]
        ),
        true,
    )
}

/// Insert a viewport and a small readable-layout stylesheet for legacy, font-era pages.
fn inject_mobile(html: &str) -> (String, bool) {
    let mut changed = false;
    let lower = html.to_ascii_lowercase();
    let mut out = html.to_string();

    if !lower.contains("name=\"viewport\"") && !lower.contains("name='viewport'") {
        let viewport = "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">";
        if let Some(start) = lower.find("<head")
            && let Some(end) = lower[start..].find('>')
        {
            let at = start + end + 1;
            out = format!("{}{}{}", &out[..at], viewport, &out[at..]);
            changed = true;
        }
    }

    if !lower.contains("id=\"ferret-mobile\"") && !lower.contains("id='ferret-mobile'") {
        let style = mobile_style();
        let lower_out = out.to_ascii_lowercase();
        if let Some(end) = lower_out.find("</head>") {
            out = format!("{}{}{}", &out[..end], style, &out[end..]);
        } else {
            out.push_str(style);
        }
        changed = true;
    }
    (out, changed)
}

fn mobile_style() -> &'static str {
    r#"<style id="ferret-mobile">
*{box-sizing:border-box}html{font-size:18px}
body{margin:0;padding:.75rem 1rem;line-height:1.7;font-family:Georgia,"Times New Roman",serif;overflow-x:hidden}
font{font-size:1rem!important;font-family:inherit!important;color:inherit!important}
[width]{width:auto!important;max-width:100%!important}[height]{height:auto!important}
table{width:100%!important;table-layout:auto!important;border-collapse:collapse!important}
td,th{width:auto!important;padding:.35rem .5rem!important;vertical-align:top!important;overflow-wrap:break-word}
img{max-width:100%!important;height:auto!important}
pre{white-space:pre-wrap!important;overflow-wrap:anywhere}
</style>"#
}

fn inject_after_html(html: &str, markup: &str) -> (String, bool) {
    let lower = html.to_ascii_lowercase();
    if let Some(start) = lower.find("<html")
        && let Some(end) = lower[start..].find('>')
    {
        let at = start + end + 1;
        return (
            format!("{}<head>{}</head>{}", &html[..at], markup, &html[at..]),
            true,
        );
    }
    (format!("{markup}{html}"), true)
}

fn inject_overlay_style(html: &str, hide_selectors: &[String]) -> String {
    let style = format!(
        "<style id=\"{}\">{}</style>",
        crate::consent::STYLE_ID,
        crate::consent::css(hide_selectors)
    );
    let lower = html.to_ascii_lowercase();
    if let Some(end) = lower.find("</head>") {
        return format!("{}{}{}", &html[..end], style, &html[end..]);
    }
    if let Some(start) = lower.find("<head")
        && let Some(end) = lower[start..].find('>')
    {
        let at = start + end + 1;
        return format!("{}{}{}", &html[..at], style, &html[at..]);
    }
    inject_after_html(html, &style).0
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
        run_with(html, &RewriteOptions::default())
    }

    fn run_with(html: &str, options: &RewriteOptions) -> RewriteOutcome {
        rewrite(
            html,
            &Url::parse("https://example.com/docs/start").expect("base"),
            options,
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
    fn the_saved_page_carries_a_csp_that_allows_local_frames() {
        let out = run("<html><head></head><body><iframe src=\"/frame\"></iframe></body></html>");
        assert!(out.html.contains("Content-Security-Policy"), "{}", out.html);
        assert!(out.html.contains("script-src 'none'"), "{}", out.html);
        assert!(out.html.contains("frame-src 'self'"), "{}", out.html);
        assert!(out.html.contains("object-src 'self'"), "{}", out.html);
    }

    #[test]
    fn a_source_charset_is_rewritten_to_utf8() {
        let out = run(r#"<html><head><meta charset="iso-8859-1"></head><body>x</body></html>"#);
        assert!(out.html.contains("charset=\"utf-8\""), "{}", out.html);
        assert!(!out.html.to_ascii_lowercase().contains("iso-8859-1"));
        assert_eq!(out.report.charset_rewritten, 1);
        assert!(!out.report.charset_added);
    }

    #[test]
    fn a_legacy_content_type_charset_is_rewritten() {
        let out = run(
            r#"<html><head><meta http-equiv="Content-Type" content="text/html; charset=gbk"></head></html>"#,
        );
        assert!(
            out.html.to_ascii_lowercase().contains("charset=utf-8"),
            "{}",
            out.html
        );
        assert!(!out.html.to_ascii_lowercase().contains("gbk"));
        assert_eq!(out.report.charset_rewritten, 1);
    }

    #[test]
    fn a_page_without_a_charset_gets_one() {
        let out = run("<html><head><title>x</title></head><body>x</body></html>");
        assert!(out.html.contains("charset=\"utf-8\""), "{}", out.html);
        assert!(out.report.charset_added);
    }

    #[test]
    fn keep_noscript_unwraps_its_content() {
        let out = run_with(
            "<html><head></head><body><noscript><p>fallback</p></noscript></body></html>",
            &RewriteOptions {
                keep_noscript: true,
                ..RewriteOptions::default()
            },
        );
        assert!(
            !out.html.to_ascii_lowercase().contains("<noscript"),
            "{}",
            out.html
        );
        assert!(out.html.contains("fallback"), "{}", out.html);
        assert_eq!(out.report.noscript_unwrapped, 1);
    }

    #[test]
    fn a_known_consent_overlay_is_removed_and_scroll_is_released() {
        let out = run_with(
            r#"<html><head><title>x</title></head><body class="modal-open prose" style="overflow: hidden; color: red" aria-hidden="true" inert><div id="__consent" class="md-consent"><div class="md-consent__overlay"></div><p>consent</p></div><article>readable</article></body></html>"#,
            &RewriteOptions {
                remove_overlays: true,
                ..RewriteOptions::default()
            },
        );
        assert!(!out.html.contains("id=\"__consent\""), "{}", out.html);
        assert!(!out.html.contains(">consent<"), "{}", out.html);
        assert!(!out.html.contains("modal-open"), "{}", out.html);
        assert!(!out.html.contains("aria-hidden"), "{}", out.html);
        assert!(!out.html.contains("inert"), "{}", out.html);
        assert!(!out.html.to_ascii_lowercase().contains("overflow: hidden"));
        assert!(out.html.contains("prose"), "{}", out.html);
        assert!(out.html.contains("color: red"), "{}", out.html);
        assert!(out.html.contains("readable"), "{}", out.html);
        assert!(out.html.contains("ferret-overlays"), "{}", out.html);
        assert!(out.report.overlays_removed >= 1);
    }

    #[test]
    fn a_caller_selector_is_hidden_but_not_removed() {
        let out = run_with(
            r#"<html><head></head><body><div class="my-overlay">custom</div></body></html>"#,
            &RewriteOptions {
                remove_overlays: true,
                hide_selectors: vec![".my-overlay".to_string()],
                ..RewriteOptions::default()
            },
        );
        assert!(out.html.contains(".my-overlay"), "{}", out.html);
        assert!(out.html.contains("my-overlay"), "{}", out.html);
        assert!(out.html.contains("ferret-overlays"), "{}", out.html);
    }

    #[test]
    fn a_functional_dialog_is_kept_when_overlays_are_removed() {
        let out = run_with(
            r#"<html><head></head><body><dialog id="search" open><p>search</p></dialog></body></html>"#,
            &RewriteOptions {
                remove_overlays: true,
                ..RewriteOptions::default()
            },
        );
        assert!(out.html.contains("<dialog"), "{}", out.html);
        assert!(out.html.contains("open"), "{}", out.html);
        assert_eq!(out.report.overlays_removed, 0);
    }

    #[test]
    fn mobile_readable_adds_a_viewport_and_stylesheet() {
        let out = run_with(
            "<html><head><title>x</title></head><body><font size=2>x</font></body></html>",
            &RewriteOptions {
                mobile_readable: true,
                ..RewriteOptions::default()
            },
        );
        assert!(out.html.contains("name=\"viewport\""), "{}", out.html);
        assert!(out.html.contains("id=\"ferret-mobile\""), "{}", out.html);
        assert!(out.report.mobile_injected);
    }

    #[test]
    fn a_dead_hint_is_removed() {
        let out = run(r#"<link rel="preconnect" href="https://cdn.example.com"><p>x</p>"#);
        assert!(!out.html.contains("preconnect"), "{}", out.html);
        assert_eq!(out.report.dead_links, 1);
    }
}
