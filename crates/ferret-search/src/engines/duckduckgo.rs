//! DuckDuckGo, via the no-script `lite` endpoint.
//!
//! The reference measured that a plain request is challenged immediately and a
//! POST form with a browser-shaped header set answers reliably, so this adapter
//! uses a POST form. The endpoint is the whole behavioural contract: if it starts
//! answering `202`, that is a challenge, not "no results".

use std::time::Duration;

use scraper::{Html, Selector};

use super::is_challenge_html;
use crate::client::{ClientError, EngineClient};
use crate::engine::{
    Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult, Transport,
};

const FORM_URL: &str = "https://lite.duckduckgo.com/lite/";

/// The origin a person would visit before searching.
///
/// Exposed so the roster can build this engine's session with the right warm-up
/// target rather than the adapter owning client construction.
pub const WARMUP: &str = "https://lite.duckduckgo.com/";

/// Headers the session carries on every request, the warm-up included.
///
/// Same reason as Bing's `SESSION_HEADERS`: a warm-up that does not name a language
/// lets the origin pick a market from the IP and keep it in a cookie, and the query's
/// own `Accept-Language` arrives too late to undo that.
pub const SESSION_HEADERS: &[(&str, &str)] = &[("Accept-Language", "en-US,en;q=0.9")];

#[derive(Debug)]
pub struct DuckDuckGoEngine {
    client: EngineClient,
    timeout: Duration,
}

impl DuckDuckGoEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }

    pub fn transport(&self) -> Transport {
        self.client.transport()
    }
}

impl Engine for DuckDuckGoEngine {
    fn name(&self) -> &'static str {
        "duckduckgo"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move {
            self.client.prepare().await;
        })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let body = format!("q={}&kl=&df=", urlencode(&query.query));
            let lang = query
                .language
                .clone()
                .unwrap_or_else(|| "en-US,en;q=0.9".to_string());

            let headers = [
                ("Accept-Language", lang.as_str()),
                ("Origin", "https://lite.duckduckgo.com"),
                ("Referer", FORM_URL),
                ("Sec-Fetch-Site", "same-origin"),
                ("Sec-Fetch-User", "?1"),
            ];

            let response = match self.client.post_form(FORM_URL, &body, &headers).await {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "duckduckgo did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("duckduckgo: {message}")));
                }
            };

            // 202 is DuckDuckGo's challenge page, not a result page.
            if response.status == 202 {
                return Err(EngineFailure::Challenge(
                    "DDG returned 202 challenge".to_string(),
                ));
            }
            if response.status == 429 {
                return Err(EngineFailure::RateLimit {
                    detail: "DDG returned 429".to_string(),
                    retry_after_ms: response
                        .header("retry-after")
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(|s| s * 1000),
                });
            }

            let html = response.body.clone();
            let results = parse_results(&html, query.max_results);

            // A page that parsed to results is a result page even if it carries a
            // captcha widget; a challenge page is a challenge whatever its status.
            if results.is_empty() && is_challenge_html(&html) {
                return Err(EngineFailure::Challenge(
                    "DDG returned a challenge page".to_string(),
                ));
            }
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "DDG returned HTTP {}",
                    response.status
                )));
            }
            Ok(results)
        })
    }
}

/// Parse the `lite` result page: `a.result-link` titles, `.result-snippet` bodies,
/// positionally paired as the reference does.
pub fn parse_results(html: &str, max_results: usize) -> Vec<RawResult> {
    let doc = Html::parse_document(html);
    let link_sel = Selector::parse("a.result-link").expect("static selector");
    let snippet_sel = Selector::parse(".result-snippet").expect("static selector");

    let links: Vec<_> = doc.select(&link_sel).collect();
    let snippets: Vec<String> = doc
        .select(&snippet_sel)
        .map(|e| e.text().collect::<String>().trim().to_string())
        .collect();

    let mut out = Vec::new();
    for (i, link) in links.iter().take(max_results).enumerate() {
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        let title = link.text().collect::<String>().trim().to_string();
        if href.is_empty() || title.is_empty() {
            continue;
        }
        let snippet = snippets.get(i).cloned().unwrap_or_default();
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title,
            url: normalise_result_url(href),
            published_date: parse_date_from_snippet(&snippet),
            snippet,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

/// Unwrap DuckDuckGo's redirector and drop tracking fragments.
pub fn normalise_result_url(href: &str) -> String {
    let href = href.trim();
    // DDG sometimes wraps outbound links as /l/?uddg=<encoded>
    if let Some(rest) = href.split("uddg=").nth(1) {
        let encoded = rest.split('&').next().unwrap_or(rest);
        if let Some(decoded) = percent_decode(encoded) {
            return decoded;
        }
    }
    if let Some(rest) = href.strip_prefix("//") {
        return format!("https://{rest}");
    }
    href.to_string()
}

fn percent_decode(raw: &str) -> Option<String> {
    let mut out = Vec::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16)?;
                let lo = (bytes[i + 2] as char).to_digit(16)?;
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    let s = String::from_utf8(out).ok()?;
    if s.starts_with("http://") || s.starts_with("https://") {
        Some(s)
    } else {
        None
    }
}

/// DDG Lite prefixes snippets with a date: `Jan 15, 2025 -` or `2025-01-15 ·`.
fn parse_date_from_snippet(snippet: &str) -> Option<String> {
    let head = snippet.trim();
    let candidate = head
        .split_once(" - ")
        .or_else(|| head.split_once(" · "))
        .map(|(d, _)| d)
        .unwrap_or(head);
    if candidate.len() < 8 || candidate.len() > 24 {
        return None;
    }
    let normalised = normalise_date(candidate)?;
    Some(normalised)
}

fn normalise_date(raw: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let raw = raw.trim();
    // ISO form already.
    if raw.len() == 10 && raw.as_bytes()[4] == b'-' {
        return Some(raw.to_string());
    }
    let (month_part, rest) = raw.split_once(' ')?;
    let month = MONTHS
        .iter()
        .position(|m| month_part.eq_ignore_ascii_case(m))?
        + 1;
    let rest = rest.replace(',', "");
    let (day, year) = rest.split_once(' ')?;
    let day: u32 = day.parse().ok()?;
    let year: u32 = year.parse().ok()?;
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn urlencode(raw: &str) -> String {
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

    const FIXTURE: &str = r#"
    <html><body><table>
      <tr><td><a class="result-link" href="https://example.com/a">First &amp; Result</a></td></tr>
      <tr><td class="result-snippet">Jan 15, 2025 - The first snippet.</td></tr>
      <tr><td><a class="result-link" href="https://example.com/b">Second Result</a></td></tr>
      <tr><td class="result-snippet">Plain snippet with no date.</td></tr>
    </table></body></html>
    "#;

    #[test]
    fn parses_titles_snippets_and_dates() {
        let results = parse_results(FIXTURE, 10);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "First & Result");
        assert_eq!(results[0].url, "https://example.com/a");
        assert_eq!(results[0].rank, 1);
        assert_eq!(results[0].published_date.as_deref(), Some("2025-01-15"));
        assert_eq!(results[1].rank, 2);
        assert!(results[1].published_date.is_none());
    }

    #[test]
    fn respects_max_results() {
        assert_eq!(parse_results(FIXTURE, 1).len(), 1);
    }

    #[test]
    fn an_empty_page_yields_no_results_and_no_error() {
        let results = parse_results("<html><body>nothing</body></html>", 10);
        assert!(results.is_empty());
    }

    #[test]
    fn a_captcha_body_is_recognised() {
        let captcha = r#"<html><body><div class="g-recaptcha"></div>
            <p>Please verify you are a human</p></body></html>"#;
        assert!(is_challenge_html(captcha));
    }

    #[test]
    fn a_normal_result_page_is_not_a_captcha() {
        assert!(!is_challenge_html(FIXTURE));
    }

    #[test]
    fn unwraps_the_uddg_redirector() {
        let href = "//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fpage&rut=abc";
        assert_eq!(normalise_result_url(href), "https://example.com/page");
    }

    #[test]
    fn leaves_a_plain_url_alone() {
        assert_eq!(
            normalise_result_url("https://example.com/x"),
            "https://example.com/x"
        );
    }

    #[test]
    fn parses_iso_and_named_dates() {
        assert_eq!(
            parse_date_from_snippet("2025-03-04 · body"),
            Some("2025-03-04".into())
        );
        assert_eq!(
            parse_date_from_snippet("Mar 4, 2025 - body"),
            Some("2025-03-04".into())
        );
        assert_eq!(parse_date_from_snippet("no date here"), None);
    }
}
