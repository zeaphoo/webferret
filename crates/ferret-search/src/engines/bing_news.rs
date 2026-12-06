//! Bing News: Bing's news vertical, reached through the ordinary `/search` endpoint.
//!
//! Same origin and session shape as the web adapter; different query parameters, different markup, and
//! its own pool entry with its own weight. `docs/spec/bing-news.md` is the written form.
//!
//! Kept as its own adapter rather than a flag on the web engine: the two parse differently, and an
//! engine whose identity depends on a parameter cannot be compared with another implementation **by
//! name**. Its telemetry name is `bing_news`, with the underscore.

use std::sync::OnceLock;
use std::time::Duration;

use scraper::{Html, Selector};

use super::bing::decode_tracker_url;
use super::{Space, is_challenge_html, percent_encode};
use crate::client::{ClientError, EngineClient};
use crate::engine::{Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult};

const SEARCH_URL: &str = "https://www.bing.com/search";

/// The origin visited before querying, and the headers that visit carries.
pub const WARMUP: &str = "https://www.bing.com/";
pub const SESSION_HEADERS: &[(&str, &str)] = &[("Accept-Language", "en-US,en;q=0.9")];

/// The four item markups the news rail ships in, as one selector group.
///
/// The layout differs by rollout and by whether the rail rendered inline. Parsing one and calling the
/// rest "no results" is how a vertical silently stops working when a frontend ships; `li.b_algo` is
/// the fallback for when the rail did not render at all, because a plain web item is a better answer
/// than a miss.
const ITEM_SELECTOR: &str = ".news-card, .news-card-body, .nws_itm, li.b_algo";
const LINK_SELECTOR: &str = "a.title, a[data-id], h2 a, h3 a, a.news-card-title";
const SNIPPET_SELECTOR: &str = ".snippet, .news-card-body-text, .b_caption p, .news-snippet";
const DATE_SELECTOR: &str = ".news_dt, .source time, time, span[aria-label]";

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

const MIN_YEAR: u32 = 1900;
const MAX_YEAR: u32 = 2200;
const MS_PER_DAY: i64 = 86_400_000;

struct Selectors {
    item: Selector,
    link: Selector,
    snippet: Selector,
    date: Selector,
}

fn selectors() -> &'static Selectors {
    static SELECTORS: OnceLock<Selectors> = OnceLock::new();
    SELECTORS.get_or_init(|| Selectors {
        item: Selector::parse(ITEM_SELECTOR).expect("static selector"),
        link: Selector::parse(LINK_SELECTOR).expect("static selector"),
        snippet: Selector::parse(SNIPPET_SELECTOR).expect("static selector"),
        date: Selector::parse(DATE_SELECTOR).expect("static selector"),
    })
}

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
                Some(language) => vec![("Accept-Language", language)],
                None => Vec::new(),
            };
            let response = match self.client.get(&url, &headers).await {
                Ok(response) => response,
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

/// The query string: the news filter, the news form id, and an English market unless the caller named
/// a country.
///
/// A named country replaces the market rather than joining it: a country is the more specific answer,
/// and sending both lets the market win on some rollouts.
pub fn search_url(query: &str, country: Option<&str>) -> String {
    let mut url = format!(
        "{SEARCH_URL}?q={}&filters=tnews&form=YFNR",
        percent_encode(query, Space::Plus)
    );
    match country {
        Some(country) => url.push_str(&format!(
            "&cc={}",
            percent_encode(&country.to_lowercase(), Space::Plus)
        )),
        None => url.push_str("&mkt=en-US&setlang=en"),
    }
    url
}

/// Parse whichever of the item markups answered.
pub fn parse_results(html: &str, max: usize) -> Vec<RawResult> {
    let doc = Html::parse_document(html);
    let selectors = selectors();
    let mut out = Vec::new();

    for item in doc.select(&selectors.item).take(max) {
        let Some(link) = item.select(&selectors.link).next() else {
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
            .select(&selectors.snippet)
            .next()
            .map(|element| element.text().collect::<String>().trim().to_string())
            .unwrap_or_default();
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title,
            // The href is a redirect through Bing's own domain; the result's URL is the
            // destination.
            url: decode_tracker_url(href),
            published_date: parse_news_date(date_of(&item, selectors), &snippet),
            snippet,
            // Position in the output, so ranks are contiguous even after a skipped item.
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

/// A card's date text.
///
/// The visible element is often left blank for Bing's own script, with the value in `aria-label`.
fn date_of(item: &scraper::ElementRef<'_>, selectors: &Selectors) -> Option<String> {
    let element = item.select(&selectors.date).next()?;
    let text = element.text().collect::<String>().trim().to_string();
    if text.is_empty() {
        Some(
            element
                .value()
                .attr("aria-label")
                .unwrap_or_default()
                .to_string(),
        )
    } else {
        Some(text)
    }
}

/// A news card's date, from either the date element or the snippet.
///
/// Bing writes both absolute ("Jan 15, 2025", "2025-01-15") and relative ("3 days ago") forms, and
/// which one appears depends on the card. Both are handled because a dated result is what makes
/// recency rankable at all.
fn parse_news_date(date_text: Option<String>, snippet: &str) -> Option<String> {
    for candidate in [date_text.as_deref().unwrap_or(""), snippet] {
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

/// `YYYY-MM-DD` or `Mon D, YYYY`, as a timestamp at midnight.
fn absolute_date(text: &str) -> Option<String> {
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        if is_iso_date(token) {
            return Some(format!("{token}T00:00:00.000Z"));
        }
    }

    let words: Vec<&str> = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .collect();
    for window in words.windows(3) {
        // Each `continue` is a *window* that is not a date, not a text that has none: a card reading
        // "Published Jan 15, 2025" must not lose its date to the first word.
        let Some(month) = month_of(window[0]) else {
            continue;
        };
        let (Ok(day), Ok(year)) = (window[1].parse::<u32>(), window[2].parse::<u32>()) else {
            continue;
        };
        if (MIN_YEAR..=MAX_YEAR).contains(&year) && (1..=31).contains(&day) {
            return Some(format!("{year:04}-{month:02}-{day:02}T00:00:00.000Z"));
        }
    }
    None
}

fn is_iso_date(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() == 10 && bytes[4] == b'-' && bytes[7] == b'-'
}

/// The month number of a three-letter month name, case-insensitively.
///
/// `get(..3)` rather than `[..3]`: a three-byte prefix index can land inside a multi-byte character,
/// and a news card with a non-ASCII first word is not a reason to panic.
fn month_of(word: &str) -> Option<u32> {
    let prefix = word.get(..3)?;
    let position = MONTHS
        .iter()
        .position(|month| prefix.eq_ignore_ascii_case(month))?;
    Some(position as u32 + 1)
}

/// `N days`, `N weeks`, `N months` before now. Hours and minutes are today.
fn relative_date(text: &str) -> Option<String> {
    for window in text.split_whitespace().collect::<Vec<_>>().windows(2) {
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
            .map(|elapsed| elapsed.as_millis() as i64)
            .unwrap_or(0);
        let date = super::json::epoch_seconds_to_iso((now - days * MS_PER_DAY) / 1000)?;
        return Some(format!("{}T00:00:00.000Z", date.split('T').next()?));
    }
    None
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
        assert_eq!(results[0].rank, 1);
        assert_eq!(results[1].rank, 2);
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
    fn a_written_date_survives_a_word_before_it() {
        // A non-month window used to end the search for one, so this card had no date at all.
        assert_eq!(
            absolute_date("Published Jan 15, 2025"),
            Some("2025-01-15T00:00:00.000Z".to_string())
        );
        assert_eq!(
            absolute_date("15 Jan 2025"),
            None,
            "the day-first form is not the one this reader handles"
        );
    }

    #[test]
    fn a_non_ascii_word_does_not_panic_the_month_reader() {
        assert_eq!(month_of("Éan"), None);
        assert_eq!(month_of("随时"), None);
        assert_eq!(month_of("Feb"), Some(2));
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
    fn hours_are_today_and_weeks_are_seven_days() {
        let today = relative_date("3 hours ago").expect("a date");
        let week = relative_date("1 week ago").expect("a date");
        assert!(today.ends_with("T00:00:00.000Z"));
        assert!(week.ends_with("T00:00:00.000Z"));
        assert!(week < today, "{week} is before {today}");
    }

    #[test]
    fn an_empty_page_is_no_results() {
        assert!(parse_results("<html></html>", 10).is_empty());
    }
}
