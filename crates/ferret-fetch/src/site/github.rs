//! GitHub: issues, pull requests, blobs, and repository landing pages.
//!
//! A GitHub page is mostly furniture — a header, a file tree, a sidebar with about/cloc/releases, a
//! footer — and the generic pass returns a summary of that furniture, because the article it finds is
//! the layout. The shapes here are the four a reader actually asked for.
//!
//! # Blobs, and why the embedded JSON comes first
//!
//! A modern blob page ships its content in
//! `<script type="application/json" data-target="react-app.embeddedData">`, under
//! `payload["codeViewBlobLayoutRoute.StyledBlob"].rawLines`. Reading that is one JSON parse of the
//! page's own data; reading the table of `.blob-code` cells instead is a DOM walk over thousands of
//! cells whose text has been split into syntax-highlight spans. The JSON is tried first and the cells
//! are the fallback, for pages rendered by an older GitHub.
//!
//! The file body is fenced with its language, because a code block without a language tag reads to a
//! model as prose.

use serde_json::{Value, json};

use super::{Extractor, Outcome, SitePage, collapse, first_text, is_host, markdown, parse_int};

pub(crate) struct Github;

pub(crate) static GITHUB: Github = Github;

impl Extractor for Github {
    fn read(&self, html: &str, url: &url::Url) -> Outcome {
        if !is_host(url, "github.com") && !is_host(url, "www.github.com") {
            return Outcome::NoMatch;
        }
        let document = scraper::Html::parse_document(html);

        // An interstitial is a page on github.com that is not a repository page. The markers are the
        // ones GitHub itself ships; matching them is cheaper than matching every chrome element.
        if let Some(reason) = blocked_marker(&document) {
            return Outcome::Blocked {
                extractor: "github",
                reason,
            };
        }

        if let Some(page) = read_issue(&document, url) {
            return Outcome::Hit(page);
        }
        if let Some(page) = read_blob(&document, url) {
            return Outcome::Hit(page);
        }
        if let Some(page) = read_repository(&document, url) {
            return Outcome::Hit(page);
        }
        Outcome::NoMatch
    }
}

/// A login wall or a rate-limit page, named rather than read.
fn blocked_marker(document: &scraper::Html) -> Option<&'static str> {
    if document
        .select(&scraper::Selector::parse("div#captcha, form[action='/login']").ok()?)
        .next()
        .is_some()
    {
        return Some("GitHub answered with a sign-in or CAPTCHA page");
    }
    None
}

// ---------------------------------------------------------------- issues and pull requests

fn read_issue(document: &scraper::Html, url: &url::Url) -> Option<SitePage> {
    let segments: Vec<&str> = url.path_segments()?.collect();
    let number = match segments.as_slice() {
        [_, _, "issues", number] | [_, _, "pull", number] => parse_int(number),
        _ => None,
    }?;

    // The title moved from `.js-issue-title` to a `bdi` inside `h1` on the React page; both spellings
    // are live, and a reader that knows one reports no title on the other.
    let title = first_text(
        document,
        &["bdi.js-issue-title", "h1 bdi", "h1 .js-issue-title", "h1"],
    )
    .map(clean_title)?;
    if title.is_empty() {
        return None;
    }

    let state = first_text(document, &["span.State", ".State", "span[title]"]).map(|state| {
        state
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    });

    let labels: Vec<String> =
        scraper::Selector::parse("a.IssueLabel, span.IssueLabel, a[data-testid='issue-label']")
            .ok()
            .map(|selector| {
                document
                    .select(&selector)
                    .map(|label| collapse(&label.text().collect::<String>()))
                    .filter(|label| !label.is_empty())
                    .collect()
            })
            .unwrap_or_default();

    let bodies = comment_bodies(document);
    let (first, rest) = bodies.split_first()?;

    let mut out = vec![format!("# {title}"), String::new()];
    let mut meta = vec![format!("Issue #{number}")];
    if let Some(state) = state.as_deref().filter(|state| !state.is_empty()) {
        meta.push(capitalise(state));
    }
    if !labels.is_empty() {
        meta.push(format!("Labels: {}", labels.join(", ")));
    }
    out.push(meta.join(" | "));
    out.push(String::new());
    out.push(first.clone());
    if !rest.is_empty() {
        out.push(String::new());
        out.push("## Comments".to_string());
        for (index, body) in rest.iter().enumerate() {
            out.push(String::new());
            out.push(format!("### Comment {}", index + 1));
            out.push(String::new());
            out.push(body.clone());
        }
    }

    let record = json!({
        "kind": if segments.get(2) == Some(&"pull") { "pull_request" } else { "issue" },
        "number": number,
        "state": state,
        "labels": labels,
        "comment_count": rest.len(),
        "body": first,
    });

    Some(SitePage {
        extractor: "github",
        title,
        markdown: out.join("\n").trim().to_string(),
        // The issue body plus its comments is the region; the timeline's events are not text.
        content_html: bodies_html(document),
        record,
    })
}

/// Every comment body in reading order: the opener's, then the replies'.
fn comment_bodies(document: &scraper::Html) -> Vec<String> {
    let Ok(selector) =
        scraper::Selector::parse(".comment-body, .js-comment-body, [data-testid='comment-body']")
    else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for body in document.select(&selector) {
        // GitHub nests the same body in both a `.js-comment-body` wrapper and its `.comment-body`
        // child; the text is identical, and a reader that keeps both prints every comment twice.
        let html = body.inner_html();
        let rendered = markdown(&html).trim().to_string();
        if rendered.is_empty() || !seen.insert(rendered.clone()) {
            continue;
        }
        out.push(rendered);
    }
    out
}

/// Every comment body's HTML, concatenated: links inside a reply are links the caller may follow.
fn bodies_html(document: &scraper::Html) -> String {
    let Ok(selector) =
        scraper::Selector::parse(".comment-body, .js-comment-body, [data-testid='comment-body']")
    else {
        return String::new();
    };
    let mut html = String::new();
    let mut seen = std::collections::HashSet::new();
    for body in document.select(&selector) {
        let inner = body.inner_html();
        if seen.insert(inner.clone()) {
            html.push_str(&inner);
            html.push('\n');
        }
    }
    html
}

fn capitalise(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// A title with the repository prefix GitHub appends removed.
fn clean_title(raw: String) -> String {
    let title = collapse(&raw);
    // `Title by owner · Pull Request #12 · owner/repo` is the document title, never the heading; the
    // heading selectors above should win, and this is the guard for when they do not.
    match title.find(" · ") {
        Some(index) => title[..index].trim().to_string(),
        None => title,
    }
}

// ---------------------------------------------------------------- blobs

fn read_blob(document: &scraper::Html, url: &url::Url) -> Option<SitePage> {
    let path = url.path();
    if !path.contains("/blob/") {
        return None;
    }
    let filename = path.rsplit('/').next().unwrap_or("file").to_string();

    if let Some((lines, language, truncated)) = embedded_blob(document) {
        return blob_page(filename, lines, language, truncated);
    }

    // Older markup: one `<td class="blob-code">` per line, each holding spans of highlighted text.
    let selector = scraper::Selector::parse("td.blob-code, .blob-code-inner").ok()?;
    let lines: Vec<String> = document
        .select(&selector)
        .map(|cell| cell.text().collect::<String>())
        .collect();
    if lines.is_empty() {
        return None;
    }
    let language = first_text(document, &["[itemprop='programmingLanguage']"]);
    blob_page(filename, lines, language, false)
}

fn blob_page(
    filename: String,
    lines: Vec<String>,
    language: Option<String>,
    truncated: bool,
) -> Option<SitePage> {
    let content = lines.join("\n");
    if content.trim().is_empty() {
        return None;
    }
    let tag = language.as_deref().map(fence_tag).unwrap_or_default();
    let markdown = format!("```{tag}\n{content}\n```");
    let record = json!({
        "kind": "blob",
        "filename": filename,
        "language": language,
        "lines": lines.len(),
        "truncated": truncated,
    });
    Some(SitePage {
        extractor: "github",
        title: filename,
        markdown,
        content_html: String::new(),
        record,
    })
}

/// The React blob payload, when the page carries one.
fn embedded_blob(document: &scraper::Html) -> Option<(Vec<String>, Option<String>, bool)> {
    let selector = scraper::Selector::parse(
        "script[type='application/json'][data-target='react-app.embeddedData']",
    )
    .ok()?;
    for script in document.select(&selector) {
        let raw = script.text().collect::<String>();
        let Ok(value) = serde_json::from_str::<Value>(raw.trim()) else {
            continue;
        };
        let payload = &value["payload"];
        let Some(lines) = payload["codeViewBlobLayoutRoute.StyledBlob"]["rawLines"].as_array()
        else {
            continue;
        };
        let lines: Vec<String> = lines
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        if lines.is_empty() {
            continue;
        }
        let blob = &payload["codeViewBlobLayoutRoute"]["blob"];
        let language = blob["language"].as_str().map(str::to_string);
        let truncated = blob["truncated"].as_bool().unwrap_or(false);
        return Some((lines, language, truncated));
    }
    None
}

/// A fence tag from a language name: lowercase alphanumerics and the three characters markdown allows.
fn fence_tag(language: &str) -> String {
    language
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '#' | '-'))
        .collect()
}

// ---------------------------------------------------------------- repository landing pages

fn read_repository(document: &scraper::Html, url: &url::Url) -> Option<SitePage> {
    let segments: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    // `/owner/repo` and `/owner/repo/` only: a deeper path is a tab the shapes above did not claim,
    // and reading a repository's file browser as its README would be a lie.
    if segments.len() != 2 {
        return None;
    }
    let repo = format!("{}/{}", segments[0], segments[1]);

    let readme = first_text(
        document,
        &["article.markdown-body", ".markdown-body", "#readme"],
    )
    .map(|_| {
        super::inner_html_of(document, "article.markdown-body")
            .or_else(|| super::inner_html_of(document, ".markdown-body"))
            .or_else(|| super::inner_html_of(document, "#readme"))
            .unwrap_or_default()
    })?;
    let body = markdown(&readme);
    if body.trim().is_empty() {
        return None;
    }

    let description = first_text(document, &[".f4.my-3", "p.f4", "[itemprop='description']"]);
    let stars = first_text(
        document,
        &["#repo-stars-counter-star", "a[href$='/stargazers']"],
    );
    let language = first_text(document, &["[itemprop='programmingLanguage']"]);

    let mut out = vec![format!("# {repo}")];
    if let Some(description) = description.as_deref() {
        out.push(String::new());
        out.push(description.to_string());
    }
    out.push(String::new());
    out.push(body);

    let record = json!({
        "kind": "repository",
        "repository": repo,
        "description": description,
        "stars": stars.as_deref().and_then(parse_int),
        "language": language,
    });
    Some(SitePage {
        extractor: "github",
        title: repo,
        markdown: out.join("\n"),
        content_html: readme,
        record,
    })
}
