//! Stack Exchange: a question, its votes and tags, and the answers in the order a reader wants them.
//!
//! The ordering is the product, not a detail. A thread's accepted answer comes first even when it has
//! fewer votes, and the remaining answers follow by vote count: "accepted, then popular" is how the
//! site itself ranks them, and an extractor that returns document order returns a thread where a
//! three-vote reply precedes the answer the asker marked as correct.
//!
//! The host list is exact-or-suffix on the parsed host: `stackoverflow.com` and `stackexchange.com`
//! plus their subdomains (`math.stackexchange.com`, `meta.stackoverflow.com`). Sites in the network
//! that carry their own domain (`askubuntu.com`, `superuser.com`) serve the same markup and are
//! matched from a second list rather than a host list that would grow with every launch.

use std::collections::HashSet;
use std::sync::OnceLock;

use serde_json::json;

use super::{Extractor, Outcome, SitePage, collapse, is_host_or_subdomain, markdown, parse_int};

pub(crate) static STACKEXCHANGE: StackExchange = StackExchange;

pub(crate) struct StackExchange;

/// Domains whose pages are Stack Exchange questions.
const DOMAINS: &[&str] = &[
    "stackoverflow.com",
    "stackexchange.com",
    "askubuntu.com",
    "superuser.com",
    "serverfault.com",
    "mathoverflow.net",
    "stackapps.com",
];

struct Selectors {
    captcha: scraper::Selector,
    title: scraper::Selector,
    question: scraper::Selector,
    body: scraper::Selector,
    tags: scraper::Selector,
    vote: scraper::Selector,
    answers: scraper::Selector,
}

fn selectors() -> &'static Selectors {
    static SELECTORS: OnceLock<Selectors> = OnceLock::new();
    SELECTORS.get_or_init(|| Selectors {
        captcha: parse("#captcha, .js-captcha"),
        title: parse("a.question-hyperlink, .question-hyperlink"),
        question: parse("#question"),
        body: parse(".s-prose, .js-post-body, .post-text"),
        tags: parse(".js-post-tag-list-wrapper .post-tag, .post-taglist .post-tag, a.post-tag"),
        vote: parse(".js-vote-count, .vote-count-post, .score"),
        answers: parse("#answers .answer, .answer"),
    })
}

/// A selector from a literal in this file. These are compile-time constants in spirit: a failure is a
/// bug here, not a property of a page, so it panics with the selector named.
fn parse(css: &str) -> scraper::Selector {
    scraper::Selector::parse(css).unwrap_or_else(|error| panic!("selector {css:?}: {error}"))
}

impl Extractor for StackExchange {
    fn read(&self, html: &str, url: &url::Url) -> Outcome {
        let known = DOMAINS
            .iter()
            .any(|domain| is_host_or_subdomain(url, domain));
        if !known {
            return Outcome::NoMatch;
        }
        let document = scraper::Html::parse_document(html);
        let selectors = selectors();

        if document.select(&selectors.captcha).next().is_some() {
            return Outcome::Blocked {
                extractor: "stackexchange",
                reason: "Stack Exchange answered with a CAPTCHA page",
            };
        }

        // A question page always has this link. Without it the page is a listing, a profile or a
        // 404 — none of which this extractor knows how to read.
        let Some(title) = document
            .select(&selectors.title)
            .next()
            .map(|link| collapse(&link.text().collect::<String>()))
            .filter(|title| !title.is_empty())
        else {
            return Outcome::NoMatch;
        };

        let Some(question_block) = document.select(&selectors.question).next() else {
            return Outcome::NoMatch;
        };
        let question_html = question_block
            .select(&selectors.body)
            .next()
            .map(|body| body.inner_html())
            .unwrap_or_default();
        let question = markdown(&question_html).trim().to_string();
        if question.is_empty() {
            return Outcome::NoMatch;
        }

        let tags = tags_of(&document);
        let votes = votes_of(
            &question_block.value().clone(),
            question_block.select(&selectors.vote).next(),
        )
        .unwrap_or(0);
        let answers = answers_of(&document);

        let mut out = vec![format!("# {title}"), String::new()];
        let mut meta = vec![format!("Votes: {votes}")];
        if !tags.is_empty() {
            meta.push(format!("Tags: {}", tags.join(", ")));
        }
        out.push(meta.join(" | "));
        out.push(String::new());
        out.push(question);

        for answer in &answers {
            out.push(String::new());
            out.push("---".to_string());
            out.push(String::new());
            out.push(if answer.accepted {
                format!("## Accepted answer ({} votes)", answer.votes)
            } else {
                format!("## Answer ({} votes)", answer.votes)
            });
            out.push(String::new());
            out.push(answer.body.clone());
        }

        let record = json!({
            "kind": "question",
            "votes": votes,
            "tags": tags,
            "answer_count": answers.len(),
            "accepted": answers.iter().any(|answer| answer.accepted),
            "answers": answers
                .iter()
                .map(|answer| json!({
                    "accepted": answer.accepted,
                    "votes": answer.votes,
                    "body": answer.body,
                }))
                .collect::<Vec<_>>(),
        });

        // The question and every answer: a link in an answer is as followable as one in the question.
        let mut content_html = question_html.clone();
        for answer in &answers {
            content_html.push('\n');
            content_html.push_str(&answer.html);
        }

        Outcome::Hit(SitePage {
            extractor: "stackexchange",
            title,
            markdown: out.join("\n").trim().to_string(),
            content_html,
            record,
        })
    }
}

fn tags_of(document: &scraper::Html) -> Vec<String> {
    let mut seen = HashSet::new();
    document
        .select(&selectors().tags)
        .map(|tag| collapse(&tag.text().collect::<String>()))
        .filter(|tag| !tag.is_empty() && seen.insert(tag.to_ascii_lowercase()))
        .collect()
}

/// The vote count for one post: the site's own `data-value`, else the element's text.
fn votes_of(post: &scraper::node::Element, vote: Option<scraper::ElementRef<'_>>) -> Option<i64> {
    if let Some(element) = vote {
        if let Some(value) = element.value().attr("data-value").and_then(parse_int) {
            return Some(value);
        }
        if let Some(value) = parse_int(&element.text().collect::<String>()) {
            return Some(value);
        }
    }
    // The score also lives on the post itself as `data-score`, which survives a page where the vote
    // widget is a custom element.
    post.attr("data-score").and_then(parse_int)
}

struct Answer {
    accepted: bool,
    votes: i64,
    body: String,
    /// The answer's own markup, so its links are collected with the question's.
    html: String,
}

fn answers_of(document: &scraper::Html) -> Vec<Answer> {
    let selectors = selectors();
    let mut out: Vec<Answer> = Vec::new();
    let mut seen = HashSet::new();
    for answer in document.select(&selectors.answers) {
        let accepted = answer
            .value()
            .classes()
            .any(|class| class == "accepted-answer");
        let html = answer
            .select(&selectors.body)
            .next()
            .map(|body| body.inner_html())
            .unwrap_or_default();
        let body = markdown(&html).trim().to_string();
        // The selector matches both `#answers .answer` and every `.answer`; a page carrying both
        // spellings would otherwise list the same answer twice.
        if body.is_empty() || !seen.insert(body.clone()) {
            continue;
        }
        let votes = votes_of(
            &answer.value().clone(),
            answer.select(&selectors.vote).next(),
        )
        .unwrap_or(0);
        out.push(Answer {
            accepted,
            votes,
            body,
            html,
        });
    }
    // Accepted first, then by votes: the site's own order, and the reason a reader opens the thread.
    out.sort_by(|a, b| b.accepted.cmp(&a.accepted).then(b.votes.cmp(&a.votes)));
    out
}
