//! Bing News: Bing's news vertical, reached through the ordinary `/search` endpoint.
//!
//! Same origin and same session shape as [`super::bing::BingEngine`], different query
//! parameters (`filters=tnews` plus the news-specific `form=YFNR`) and different markup.
//! Its telemetry name is `bing_news` with an underscore — that is the name the reference's
//! adapter reports, and every cross-implementation comparison is by name.
//!
//! Kept as its own adapter rather than a flag on the web engine: the two parse differently,
//! the news vertical is a different pool entry with a different weight, and an engine that
//! changes what it is depending on a parameter cannot be compared by name.

use std::time::Duration;

use scraper::{Html, Selector};

use super::bing::decode_tracker_url;
use super::is_challenge_html;
use crate::client::{ClientError, EngineClient};
use crate::engine::{Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult};

const SEARCH_URL: &str = "https://www.bing.com/search";

/// The origin visited before querying, and the headers that visit carries.
pub const WARMUP: &str = "https://www.bing.com/";
pub const SESSION_HEADERS: &[(&str, &str)] = &[("Accept-Language", "en-US,en;q=0.9")];

pub struct BingNewsEngine {
    client: EngineClient,
    timeout: Duration,
}

impl BingNewsEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

impl std::fmt::Debug for BingNewsEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BingNewsEngine")
    }
}

impl Engine for BingNewsEngine {
    fn name(&self) -> &'static str {
        "bing_news"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = search_url(&query.query, query.country.as_deref());
            let headers: Vec<(&str, &str)> = match query.language.as_deref() {
                Some(lang) => vec![("Accept-Language", lang)],
                None => Vec::new(),
            };
            let response = match self.client.get(&url, &headers).await {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "bing_news did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("bing_news: {message}")));
                }
            };
            if response.status == 429 {
                return Err(EngineFailure::RateLimit {
                    detail: "bing_news returned 429".to_string(),
                    retry_after_ms: None,
                });
            }
            if is_challenge_html(&response.body) {
                return Err(EngineFailure::Challenge(
                    "bing_news returned a challenge page".to_string(),
                ));
            }
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "bing_news returned HTTP {}",
                    response.status
                )));
            }
            Ok(parse_results(&response.body, query.max_results))
        })
    }
}

/// The query string the reference uses: the news filter, the news form id, and an English
/// market unless the caller named a country.
pub fn search_url(query: &str, country: Option<&str>) -> String {
    let mut url = format!("{SEARCH_URL}?q={}&filters=tnews&form=YFNR", encode(query));
    match country {
        Some(country) => url.push_str(&format!("&cc={}", encode(&country.to_lowercase()))),
        None => url.push_str("&mkt=en-US&setlang=en"),
    }
    url
}

/// Parse whichever of Bing's four news markup variants answered.
///
/// The reference tries all four because the layout differs by rollout and by whether the
/// news rail rendered inline: `.news-card`, `.news-card-body`, `.nws_itm`, and plain
/// `li.b_algo` as the fallback. Trying one and calling the rest "no results" is how a
/// vertical silently stops working when a frontend ships.
pub fn parse_results(html: &str, max: usize) -> Vec<RawResult> {
    let doc = Html::parse_document(html);
    let item_sel =
        Selector::parse(".news-card, .news-card-body, .nws_itm, li.b_algo").expect("static");
    let link_sel =
        Selector::parse("a.title, a[data-id], h2 a, h3 a, a.news-card-title").expect("static");
    let snippet_sel =
        Selector::parse(".snippet, .news-card-body-text, .b_caption p, .news-snippet")
            .expect("static");
    let date_sel =
        Selector::parse(".news_dt, .source time, time, span[aria-label]").expect("static");

    let mut out = Vec::new();
    for item in doc.select(&item_sel).take(max) {
        let Some(link) = item.select(&link_sel).next() else {
            continue;
        };
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        let title = link.text().collect::<String>().trim().to_string();
        if href.is_empty() || title.is_empty() {
            continue;
        }
        let snippet = item
            .select(&snippet_sel)
            .next()
            .map(|e| e.text().collect::<String>().trim().to_string())
            .unwrap_or_default();
        // The relative form ("3 days ago") usually lives in `aria-label`, because the
        // visible element is left empty for Bing's own script to fill in.
        let date_text = item.select(&date_sel).next().map(|e| {
            let text = e.text().collect::<String>().trim().to_string();
            if text.is_empty() {
                e.value().attr("aria-label").unwrap_or_default().to_string()
            } else {
                text
            }
        });
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title,
            url: decode_tracker_url(href),
            published_date: parse_news_date(date_text.as_deref(), &snippet),
            snippet,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

/// A news card's date, from either the date element or the snippet.
///
/// Bing writes both absolute ("Jan 15, 2025", "2025-01-15") and relative ("3 days ago")
/// forms, and which one appears depends on the card. Both are handled because a news
/// result without its date is a news result that cannot be ranked by recency.
fn parse_news_date(date_text: Option<&str>, snippet: &str) -> Option<String> {
    for candidate in [date_text.unwrap_or(""), snippet] {
        if candidate.is_empty() {
            continue;
        }
        if let Some(date) = absolute_date(candidate) {
            return Some(date);
        }
        if let Some(date) = relative_date(candidate) {
            return Some(date);
        }
    }
    None
}

fn absolute_date(text: &str) -> Option<String> {
    // 2025-01-15
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        if token.len() == 10 && token.as_bytes()[4] == b'-' && token.as_bytes()[7] == b'-' {
            return Some(format!("{token}T00:00:00.000Z"));
        }
    }
    // Jan 15, 2025
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let words: Vec<&str> = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .collect();
    for window in words.windows(3) {
        let month = MONTHS
            .iter()
            .position(|m| window[0].len() >= 3 && window[0][..3].eq_ignore_ascii_case(m))?;
        let day: u32 = window[1].parse().ok()?;
        let year: u32 = window[2].parse().ok()?;
        if (1900..=2200).contains(&year) && (1..=31).contains(&day) {
            return Some(format!("{year:04}-{:02}-{day:02}T00:00:00.000Z", month + 1));
        }
    }
    None
}

fn relative_date(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    for window in words.windows(2) {
        let Ok(amount) = window[0].parse::<i64>() else {
            continue;
        };
        let unit = window[1].to_ascii_lowercase();
        let days = if unit.starts_with("day") {
            amount
        } else if unit.starts_with("hour") || unit.starts_with("minute") {
            0
        } else if unit.starts_with("week") {
            amount * 7
        } else if unit.starts_with("month") {
            amount * 30
        } else {
            continue;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let then = now - days * 86_400_000;
        let date = super::json::epoch_seconds_to_iso(then / 1000)?;
        return Some(format!("{}T00:00:00.000Z", date.split('T').next()?));
    }
    None
}

fn encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEWS_CARD: &str = r#"
    <html><body><ol>
      <li class="news-card">
        <a class="title" href="https://example.com/story">A news story</a>
        <div class="snippet">Something happened</div>
        <span class="news_dt" aria-label="3 days ago"></span>
      </li>
      <li class="nws_itm">
        <h2><a href="https://example.com/second">Second story</a></h2>
        <div class="b_caption"><p>Jan 15, 2025 · more</p></div>
      </li>
    </ol></body></html>
    "#;

    #[test]
    fn the_query_carries_the_news_filter_and_form() {
        let url = search_url("rust release", None);
        assert!(url.contains("filters=tnews"), "{url}");
        assert!(url.contains("form=YFNR"), "{url}");
        assert!(url.contains("mkt=en-US"), "{url}");
        assert!(url.contains("q=rust+release"), "{url}");
    }

    #[test]
    fn a_named_country_replaces_the_default_market() {
        let url = search_url("x", Some("DE"));
        assert!(url.contains("&cc=de"), "{url}");
        assert!(
            !url.contains("mkt="),
            "a country is a more specific market than mkt"
        );
    }

    #[test]
    fn both_news_markup_variants_parse() {
        let results = parse_results(NEWS_CARD, 10);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "A news story");
        assert_eq!(results[0].snippet, "Something happened");
        assert!(
            results[0].published_date.is_some(),
            "a relative date is a date"
        );
        assert_eq!(results[1].title, "Second story");
        assert_eq!(
            results[1].published_date.as_deref(),
            Some("2025-01-15T00:00:00.000Z")
        );
    }

    #[test]
    fn a_b_algo_item_is_a_fallback_not_a_miss() {
        let html = r#"<ol><li class="b_algo"><h2><a href="https://e.com/x">Inline result</a></h2>
            <div class="b_caption"><p>text</p></div></li></ol>"#;
        let results = parse_results(html, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Inline result");
    }

    #[test]
    fn an_iso_date_in_the_snippet_is_read() {
        assert_eq!(
            parse_news_date(None, "2025-03-04 — something happened"),
            Some("2025-03-04T00:00:00.000Z".to_string())
        );
    }

    #[test]
    fn a_card_without_a_date_has_no_date() {
        let html = r#"<ol><li class="news-card"><a class="title" href="https://e.com/a">T</a>
            <div class="snippet">no date here</div></li></ol>"#;
        assert!(
            parse_results(html, 10)[0].published_date.is_none(),
            "an undated news card must not invent a date"
        );
    }

    #[test]
    fn an_empty_page_is_no_results() {
        assert!(parse_results("<html></html>", 10).is_empty());
    }
}
