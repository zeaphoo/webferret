//! Built-in engine adapters.
//!
//! One module per engine. Each adapter parses the minimal HTML it needs with CSS
//! selectors, and maps every non-success outcome onto a [`crate::engine::EngineFailure`].
//! Nothing here retries, paces or scores — that is the orchestrator's job.

pub mod bing;
pub mod bing_news;
pub mod code;
pub mod crates_io;
mod duckduckgo;
pub mod feeds;
pub mod images;
pub mod json;
pub mod longtail;
pub mod papers;
pub mod refs;
mod wikipedia;

pub use bing::{BingEngine, SESSION_HEADERS as BING_SESSION_HEADERS, WARMUP as BING_WARMUP};
pub use duckduckgo::{
    DuckDuckGoEngine, SESSION_HEADERS as DUCKDUCKGO_SESSION_HEADERS, WARMUP as DUCKDUCKGO_WARMUP,
};
pub use wikipedia::WikipediaEngine;

/// How a space is spelled in a query string.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Space {
    /// `+`, which is form encoding — what a search box sends.
    Plus,
    /// `%20`, which is what a path or an opaque value needs.
    Percent20,
}

/// Percent-encode everything outside the unreserved set `[A-Za-z0-9-_.~]`.
///
/// One function for all three adapters that build a query string: the two spellings of a space are a
/// parameter, and an encoder that differs per adapter is a difference nobody meant to introduce.
pub fn percent_encode(raw: &str, space: Space) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push_str(match space {
                Space::Plus => "+",
                Space::Percent20 => "%20",
            }),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// True when an HTML body is a captcha / bot-check interstitial rather than a
/// result page.
///
/// Shared by adapters because the markers are not engine-specific, and because a
/// captcha that parses as zero results makes a blocked pool look healthy — the
/// failure mode this function exists to prevent.
/// True when an engine answered, but with nothing the query is about.
///
/// An engine can serve a decoy rather than a block: a page that parses cleanly, with
/// the query in its own title, and ten results about something else entirely. Bing
/// does exactly this from this host — a `postgres logical replication` search
/// returned ten results about TikTok in Chinese, under a page titled `postgres
/// logical replication - Search`. Measured frequency on a fresh session: it lands on
/// the session's first answered request often enough that one query in six was
/// affected.
///
/// So "parsed zero results" and "parsed results about nothing" are the same problem
/// from the caller's side, and both warrant asking again. Deliberately not a
/// challenge: a challenge needs a browser, a decoy only needs a second request.
pub fn is_decoy(query: &str, results: &[crate::engine::RawResult]) -> bool {
    if results.is_empty() {
        // Nothing to judge. An engine that answered with no results is reported as such,
        // not silently re-requested.
        return false;
    }
    // The set test, not the per-result one. "Is any single result about the query" is the
    // wrong question: a set of ten real Stack Overflow pages about a borrow error shares
    // little literal text with `error[E0499] cannot borrow as mutable` and is still the
    // answer. Judging them one by one called that a decoy and retried, and the retry's
    // empty page replaced it.
    let judges: Vec<crate::off_query::Judge<'_>> = results
        .iter()
        .map(|r| crate::off_query::Judge {
            title: &r.title,
            snippet: &r.snippet,
            url: &r.url,
        })
        .collect();
    crate::off_query::is_off_query_set(query, &judges)
}

pub fn is_challenge_html(html: &str) -> bool {
    let sample: String = html
        .chars()
        .take(8000)
        .collect::<String>()
        .to_ascii_lowercase();
    sample.contains("select all squares containing")
        || sample.contains("please verify you are a human")
        || sample.contains("please verify you are human")
        || sample.contains("cf-challenge")
        || sample.contains("g-recaptcha")
        || sample.contains("h-captcha")
        || sample.contains("challenges.cloudflare.com")
        || sample.contains("hcaptcha.com")
        || sample.contains("<title>captcha")
}

/// True when an HTML body looks like an unrendered or empty shell with no result
/// container at all. Used only to sharpen an "empty answer" into a warning.
pub fn looks_like_empty_serp(html: &str) -> bool {
    !html.contains("b_algo") && !html.contains("result-link")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::RawResult;

    fn result(title: &str, snippet: &str) -> RawResult {
        RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url: "https://example.com/x".to_string(),
            snippet: snippet.to_string(),
            published_date: None,
            rank: 1,
        }
    }

    #[test]
    fn a_set_of_unrelated_pages_is_a_decoy() {
        let page = vec![
            result("Powerball Draw Result", "winning numbers"),
            result("King Seiko straps", "leather watch bands"),
            result("Yoga Clothes", "activewear"),
        ];
        assert!(is_decoy("postgres logical replication", &page));
    }

    #[test]
    fn a_single_on_topic_result_is_enough_to_excuse_the_set() {
        // The decoy judgement is "nothing here is about the query", not "most of this
        // is". A real SERP with a weak tail must not be thrown away and re-requested.
        let page = vec![
            result("Powerball Draw Result", "winning numbers"),
            result("PostgreSQL logical replication", "how to set it up"),
        ];
        assert!(!is_decoy("postgres logical replication", &page));
    }

    #[test]
    fn an_empty_set_is_not_a_decoy() {
        // Nothing to judge. An engine that answered with no results is reported as
        // such, not silently re-requested.
        assert!(!is_decoy("postgres logical replication", &[]));
    }
}
