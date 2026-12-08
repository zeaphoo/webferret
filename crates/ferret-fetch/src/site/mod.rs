//! Site extractors: a body that says what kind of page it is, read the way that page is meant to be
//! read.
//!
//! Behaviour is specified in `docs/spec/site-extractors.md`. A site extractor is not a new tool and
//! not a model call: it is a scoped replacement for the readability pass, chosen by **host, path and
//! markup together**, and it either returns the page's own shape or declines. Declining puts the page
//! back on the generic path, which is the correct outcome for a login wall, a challenge page, or a
//! redesign — a site-shaped answer invented from chrome is worse than the generic one.
//!
//! # Why a registry rather than a match in `extract`
//!
//! The generic pass answers "what text is on this page". These answer "what did this page *mean*":
//! a GitHub blob is a file, an issue is a title plus a timeline, a Stack Exchange question is an
//! accepted answer and the rest by votes. Each of those is a small module with its own fixtures, and
//! the registry keeps the list of known sites in one place — with the order made explicit, because
//! first match wins and a documentation host can also be a GitHub Pages host.
//!
//! # What a hit replaces, and what it does not
//!
//! A hit replaces the **title, the markdown body, and the region links and images are collected
//! from** — nothing else. Metadata still comes from the document's own `<meta>`/JSON-LD, because a
//! site shape is about the body and the head is not shaped by the site. A hit can therefore improve
//! the prose and leave a page's `og:image` untouched, which is what the split is for.
//!
//! # No extra requests, ever
//!
//! Every extractor reads the HTML it was handed. The GitHub raw-file fallback the reference performs
//! is deliberately absent: a fetch that quietly issues a second request to another host is a fetch
//! whose egress, cache and SSRF story the caller can no longer reason about.

use serde_json::Value;

mod amazon;
mod docs;
mod github;
mod reddit;
mod stackexchange;
mod youtube;

#[cfg(test)]
mod tests;

/// One page, read in the shape its site is known for.
#[derive(Debug, Clone)]
pub struct SitePage {
    /// The extractor that produced this, as its registry name: `github`, `stackexchange`, `mdn`,
    /// `docusaurus`, `mkdocs`, `sphinx`, `gitbook`, `reddit`, `youtube`, `amazon`.
    pub extractor: &'static str,
    pub title: String,
    pub markdown: String,
    /// The region the markdown came from.
    ///
    /// Links and images are collected from here rather than from the document, so a page's body
    /// links are the body's links and not the header's. Empty means "the extractor did not scope a
    /// region", and the caller falls back to the document.
    pub content_html: String,
    /// The structured record this site is known for. Serialised into `extract mode=site`'s `data`.
    pub record: Value,
}

/// What a body and a URL produced.
#[derive(Debug, Clone)]
pub enum Outcome {
    /// A known site, read in its own shape.
    Hit(SitePage),
    /// A known site whose body is a challenge or interstitial page rather than content.
    ///
    /// This is a distinct answer rather than a miss: falling through to readability on a blocked
    /// Reddit or Amazon body produces a confident-looking summary of the block page, which is the
    /// failure mode this variant exists to prevent.
    Blocked {
        extractor: &'static str,
        reason: &'static str,
    },
    /// Not a known site, or a known site whose page is not the shape this build reads.
    NoMatch,
}

/// The names this build knows, in dispatch order.
pub const NAMES: [&str; 10] = [
    "github",
    "stackexchange",
    "mdn",
    "docusaurus",
    "mkdocs",
    "sphinx",
    "gitbook",
    "reddit",
    "youtube",
    "amazon",
];

/// Read one body with the site extractor that matches it.
///
/// Order is deliberate and first-hit-wins: `github` before the documentation profiles (a project's
/// docs may be served by any of them), and `reddit` before the generic path so a block page is
/// refused rather than summarised.
pub fn extract(html: &str, url: &str) -> Outcome {
    if html.trim().is_empty() {
        return Outcome::NoMatch;
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return Outcome::NoMatch;
    };

    for extractor in [
        &github::GITHUB as &dyn Extractor,
        &stackexchange::STACKEXCHANGE,
        &docs::DOCS,
        &reddit::REDDIT,
        &youtube::YOUTUBE,
        &amazon::AMAZON,
    ] {
        match extractor.read(html, &parsed) {
            Outcome::NoMatch => continue,
            found => return found,
        }
    }
    Outcome::NoMatch
}

/// The shape every site extractor shares.
///
/// A trait rather than six free functions so the dispatch above is one list instead of one `if` chain,
/// and so a new site cannot be added without answering the same two questions: which pages are yours,
/// and what does one look like.
pub trait Extractor: Sync {
    fn read(&self, html: &str, url: &url::Url) -> Outcome;
}

/// True when the URL's host is exactly `host`, case-insensitively.
pub(crate) fn is_host(url: &url::Url, host: &str) -> bool {
    url.host_str()
        .is_some_and(|actual| actual.eq_ignore_ascii_case(host))
}

/// True when the URL's host is `domain` or a subdomain of it.
///
/// A suffix test on the parsed host, not a `contains` on the URL: `github.com.evil.example` and
/// `notgithub.com` are different sites, and an extractor that cannot tell them apart is a
/// phishing aid.
pub(crate) fn is_host_or_subdomain(url: &url::Url, domain: &str) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// The HTML→markdown conversion every extractor uses.
///
/// One function, so the markdown a site extractor produces is folded the same way the generic pass
/// folds its own: blank-line runs collapsed, trailing spaces trimmed. Two renderers would mean two
/// dialects of the same tool's output.
pub(crate) fn markdown(html: &str) -> String {
    crate::extract::render_markdown(html).unwrap_or_default()
}

/// A trimmed text extraction, or `None` when the element is absent or blank.
pub(crate) fn text_of(document: &scraper::Html, selector: &str) -> Option<String> {
    let selector = scraper::Selector::parse(selector).ok()?;
    document
        .select(&selector)
        .next()
        .map(|element| collapse(&element.text().collect::<String>()))
        .filter(|text| !text.is_empty())
}

/// The first non-blank text among several selectors, in order.
pub(crate) fn first_text(document: &scraper::Html, selectors: &[&str]) -> Option<String> {
    selectors.iter().find_map(|css| text_of(document, css))
}

/// Collapse runs of whitespace, the way a reader reads them.
pub(crate) fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The inner HTML of the first element matching `css`.
pub(crate) fn inner_html_of(document: &scraper::Html, css: &str) -> Option<String> {
    let selector = scraper::Selector::parse(css).ok()?;
    document
        .select(&selector)
        .next()
        .map(|element| element.inner_html())
        .filter(|html| !html.trim().is_empty())
}

/// An integer read from an attribute or from text, with a leading sign, thousands separators, and
/// the `k`/`m`/`b` suffixes sites use for large counts.
///
/// Votes, scores and star counts arrive as `"412"`, `"-3"`, `"1,234"` and `"1.2k"`; a reader that
/// only parses bare digits reports zero for all but the first.
pub(crate) fn parse_int(raw: &str) -> Option<i64> {
    let start = raw.find(|c: char| c.is_ascii_digit() || c == '-' || c == '+')?;
    let mut number = String::new();
    let mut dot = false;
    let mut scale = 1_i64;

    for c in raw[start..].chars() {
        match c {
            '0'..='9' => number.push(c),
            ',' | '\u{a0}' => {}
            '-' | '+' if number.is_empty() => number.push(c),
            '.' if !dot => {
                dot = true;
                number.push('.');
            }
            _ => {
                scale = match c.to_ascii_lowercase() {
                    'k' => 1_000,
                    'm' => 1_000_000,
                    'b' => 1_000_000_000,
                    _ => 1,
                };
                break;
            }
        }
    }
    let value: f64 = number.parse().ok()?;
    Some((value * scale as f64).round() as i64)
}

/// A page profile: the declarative form of "this host serves documents with this content region".
///
/// Everything a documentation extractor needs is in this table — hosts, the region, and the chrome to
/// drop inside it — so `docs.rs` is one loop over profiles rather than four near-identical
/// functions. Framework detection is by markup because the same framework is deployed on thousands of
/// hosts, and a host list would be a list that is always wrong.
pub(crate) struct Profile {
    pub name: &'static str,
    /// Hosts whose whole site is this profile's, when the profile is host-scoped (`mdn`).
    pub hosts: &'static [&'static str],
    /// Markers in the raw HTML that identify the framework, when the profile is markup-scoped.
    pub markers: &'static [&'static str],
    /// Content regions, in order of preference.
    pub content: &'static [&'static str],
    /// Elements dropped from inside the region.
    pub strip: &'static [&'static str],
}
