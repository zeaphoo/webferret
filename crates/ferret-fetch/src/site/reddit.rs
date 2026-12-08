//! Reddit threads, and the block page that is not one.
//!
//! The markup read here is the server-rendered thread — `old.reddit.com`, and any page that still
//! ships the `#siteTable` / `.commentarea` shape. The modern client is a JavaScript application whose
//! HTML carries no thread, so on `www.reddit.com` this extractor usually finds nothing and declines;
//! declining is the correct answer, and the fetch tier's browser escalation is the way to get the
//! rendered body.
//!
//! # The block page
//!
//! Reddit's edge answers a flagged client with a small "blocked by network security" page and a 200.
//! A reader that parses it as a thread produces a title, no body and no comments — a confident summary
//! of a page that said nothing. The phrases below are matched against the first ten kilobytes (block
//! bodies are banners at the top; scanning megabytes of legitimate HTML would be waste) and produce
//! [`Outcome::Blocked`] rather than a miss, so the caller is told what happened.
//!
//! # Flattening
//!
//! Replies are read in document order and sorted by score, not nested: a thread's value to a reader is
//! "what does the community think", and a tree in JSON is a shape every caller then has to flatten
//! itself. Depth is not carried, and that is a boundary rather than an oversight.

use std::sync::OnceLock;

use serde_json::json;

use super::{Extractor, Outcome, SitePage, collapse, is_host_or_subdomain, markdown, parse_int};

pub(crate) static REDDIT: Reddit = Reddit;

pub(crate) struct Reddit;

/// Phrases Reddit's edge puts on a block page. Matched lowercase against the top of the body.
const BLOCK_PHRASES: &[&str] = &[
    "blocked by network security",
    "whoa there, partner",
    "our cdn was unable to reach our servers",
    "access to this page has been denied",
    "you've been blocked",
];

const BLOCK_SCAN_BYTES: usize = 10_000;

struct Selectors {
    thing: scraper::Selector,
    title: scraper::Selector,
    post_body: scraper::Selector,
    comments: scraper::Selector,
    comment_author: scraper::Selector,
    comment_score: scraper::Selector,
    comment_body: scraper::Selector,
    time: scraper::Selector,
}

fn selectors() -> &'static Selectors {
    static SELECTORS: OnceLock<Selectors> = OnceLock::new();
    SELECTORS.get_or_init(|| Selectors {
        thing: parse("#siteTable .thing.link, #siteTable .thing, .thing.link"),
        title: parse("a.title, p.title a"),
        post_body: parse(".expando .usertext-body .md, .expando .md"),
        comments: parse(".commentarea .thing.comment"),
        comment_author: parse(".tagline .author"),
        comment_score: parse(".tagline .score"),
        comment_body: parse(".entry .usertext-body .md, .usertext-body .md"),
        time: parse("time[datetime]"),
    })
}

fn parse(css: &str) -> scraper::Selector {
    scraper::Selector::parse(css).unwrap_or_else(|error| panic!("selector {css:?}: {error}"))
}

impl Extractor for Reddit {
    fn read(&self, html: &str, url: &url::Url) -> Outcome {
        if !is_host_or_subdomain(url, "reddit.com") && !is_host_or_subdomain(url, "redd.it") {
            return Outcome::NoMatch;
        }
        if let Some(reason) = blocked(html) {
            return Outcome::Blocked {
                extractor: "reddit",
                reason,
            };
        }
        match read_thread(html) {
            Some(page) => Outcome::Hit(page),
            // A known host, a recognisable page, but not the thread shape: decline and let the
            // generic pass (or the browser rung) handle it.
            None => Outcome::NoMatch,
        }
    }
}

/// The block-page sentence, when the body is one.
fn blocked(html: &str) -> Option<&'static str> {
    let head = &html[..html.len().min(BLOCK_SCAN_BYTES)];
    let lowered = head.to_ascii_lowercase();
    BLOCK_PHRASES
        .iter()
        .any(|phrase| lowered.contains(phrase))
        .then_some("Reddit answered with an anti-bot block page instead of the thread")
}

struct Comment {
    author: String,
    score: i64,
    body: String,
}

fn read_thread(html: &str) -> Option<SitePage> {
    let document = scraper::Html::parse_document(html);
    let selectors = selectors();

    let thing = document.select(&selectors.thing).next()?;
    let subreddit = thing
        .value()
        .attr("data-subreddit")
        .map(str::to_string)
        .or_else(|| {
            thing
                .select(&parse(".subreddit"))
                .next()
                .map(|element| collapse(&element.text().collect::<String>()))
        })
        .map(|value| {
            value
                .trim_start_matches("/r/")
                .trim_start_matches("r/")
                .to_string()
        })
        .filter(|value| !value.is_empty())?;

    let title = thing
        .select(&selectors.title)
        .next()
        .map(|element| collapse(&element.text().collect::<String>()))
        .filter(|title| !title.is_empty())?;

    let author = thing
        .value()
        .attr("data-author")
        .map(str::to_string)
        .or_else(|| {
            thing
                .select(&parse(".tagline .author"))
                .next()
                .map(|element| collapse(&element.text().collect::<String>()))
        })
        .filter(|author| !author.is_empty())
        .unwrap_or_else(|| "[deleted]".to_string());

    let score = thing
        .select(&parse(".midcol .score, .score.likes"))
        .next()
        .and_then(|element| {
            element
                .value()
                .attr("title")
                .and_then(parse_int)
                .or_else(|| parse_int(&element.text().collect::<String>()))
        })
        .unwrap_or(0);

    let upvote_ratio = thing
        .value()
        .attr("data-upvote-ratio")
        .and_then(|raw| raw.trim().parse::<f64>().ok())
        // Reddit ships the ratio as 0..1; a percentage is normalised so callers can rely on one range.
        .map(|ratio| if ratio > 1.0 { ratio / 100.0 } else { ratio });

    let posted_at = thing
        .select(&selectors.time)
        .next()
        .and_then(|time| time.value().attr("datetime").map(str::to_string));

    let body = thing
        .select(&selectors.post_body)
        .next()
        .map(|element| markdown(&element.inner_html()).trim().to_string())
        .filter(|body| !body.is_empty())
        .unwrap_or_else(|| "[deleted]".to_string());

    let mut content_html = thing
        .select(&selectors.post_body)
        .next()
        .map(|element| element.inner_html())
        .unwrap_or_default();

    let mut comments: Vec<Comment> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut comment_html: Vec<String> = Vec::new();
    for comment in document.select(&selectors.comments) {
        let author = comment
            .value()
            .attr("data-author")
            .map(str::to_string)
            .or_else(|| {
                comment
                    .select(&selectors.comment_author)
                    .next()
                    .map(|element| collapse(&element.text().collect::<String>()))
            })
            .filter(|author| !author.is_empty())
            .unwrap_or_else(|| "[deleted]".to_string());
        let score = comment
            .value()
            .attr("data-score-likes")
            .and_then(parse_int)
            .or_else(|| {
                comment
                    .select(&selectors.comment_score)
                    .next()
                    .and_then(|element| {
                        element
                            .value()
                            .attr("title")
                            .and_then(parse_int)
                            .or_else(|| parse_int(&element.text().collect::<String>()))
                    })
            })
            .unwrap_or(0);
        let html = comment
            .select(&selectors.comment_body)
            .next()
            .map(|element| element.inner_html())
            .unwrap_or_default();
        let body = markdown(&html).trim().to_string();
        let body = if body.is_empty() {
            "[deleted]".to_string()
        } else {
            body
        };
        if !seen.insert((author.clone(), body.clone())) {
            continue;
        }
        if !html.trim().is_empty() {
            comment_html.push(html);
        }
        comments.push(Comment {
            author,
            score,
            body,
        });
    }
    // By score: the community's answer first. The site does this for the default sort too.
    comments.sort_by_key(|comment| -comment.score);

    for html in &comment_html {
        content_html.push('\n');
        content_html.push_str(html);
    }

    let mut out = vec![format!("# {title}"), String::new()];
    let mut meta = vec![
        format!("Subreddit: r/{subreddit}"),
        format!("Author: u/{author}"),
        format!("Score: {score}"),
    ];
    if let Some(ratio) = upvote_ratio {
        meta.push(format!("Upvote ratio: {ratio}"));
    }
    if let Some(posted) = posted_at.as_deref() {
        meta.push(format!("Posted: {posted}"));
    }
    out.push(meta.join(" | "));
    out.push(String::new());
    out.push(body.clone());
    if !comments.is_empty() {
        out.push(String::new());
        out.push("## Comments".to_string());
        for comment in &comments {
            out.push(String::new());
            out.push(format!(
                "### u/{} — {} points",
                comment.author, comment.score
            ));
            out.push(String::new());
            out.push(comment.body.clone());
        }
    }

    let record = json!({
        "kind": "thread",
        "subreddit": subreddit,
        "author": author,
        "score": score,
        "upvote_ratio": upvote_ratio,
        "posted_at": posted_at,
        "comments": comments
            .iter()
            .map(|comment| json!({
                "author": comment.author,
                "score": comment.score,
                "body": comment.body,
            }))
            .collect::<Vec<_>>(),
    });

    Some(SitePage {
        extractor: "reddit",
        title,
        markdown: out.join("\n").trim().to_string(),
        content_html,
        record,
    })
}
