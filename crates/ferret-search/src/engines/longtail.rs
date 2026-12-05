//! The long-tail web indexes: Mojeek, Marginalia and mwmbl.
//!
//! All three are `optIn` in the reference, and each for a measured reason: Mojeek answers
//! most keyless callers with a challenge page, Marginalia rate-limits its shared public key
//! aggressively, and mwmbl was on topic for 16 of 20 probe queries — short of the bar for a
//! default engine, but useful to a caller who names it.
//!
//! Why they are worth having at all: each runs its **own** index, so they share no upstream
//! with the major engines. That is a genuinely independent signal, which is what dilutes a
//! single engine's brand-collision answers once the pool is fused.

use std::time::Duration;

use scraper::{Html, Selector};
use serde_json::Value;

use super::json::{as_str, truncate};
use crate::client::{ClientError, EngineClient};
use crate::engine::{Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult};

const SNIPPET_LIMIT: usize = 200;

pub struct MojeekEngine {
    client: EngineClient,
    timeout: Duration,
}

impl MojeekEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

impl std::fmt::Debug for MojeekEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MojeekEngine")
    }
}

impl Engine for MojeekEngine {
    fn name(&self) -> &'static str {
        "mojeek"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = format!("https://www.mojeek.com/search?q={}", encode(&query.query));
            let response = match self
                .client
                .get(
                    &url,
                    &[(
                        "Accept",
                        "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                    )],
                )
                .await
            {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "mojeek did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("mojeek: {message}")));
                }
            };
            if response.status == 429 {
                return Err(EngineFailure::RateLimit {
                    detail: "mojeek returned 429".to_string(),
                    retry_after_ms: None,
                });
            }
            if super::is_challenge_html(&response.body) {
                return Err(EngineFailure::Challenge(
                    "mojeek returned a challenge page".to_string(),
                ));
            }
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "mojeek returned HTTP {}",
                    response.status
                )));
            }
            Ok(parse_mojeek(&response.body, query.max_results))
        })
    }
}

pub fn parse_mojeek(html: &str, max: usize) -> Vec<RawResult> {
    let doc = Html::parse_document(html);
    let item_sel =
        Selector::parse("ul.results-standard li, .results .result").expect("static selector");
    let anchor_sel = Selector::parse("a.title, h2 a.title, h2 a, a").expect("static selector");
    let snippet_sel = Selector::parse("p.s, .description").expect("static selector");

    let mut out = Vec::new();
    for item in doc.select(&item_sel).take(max) {
        let Some(anchor) = item.select(&anchor_sel).next() else {
            continue;
        };
        let Some(href) = anchor.value().attr("href") else {
            continue;
        };
        let title = anchor.text().collect::<String>().trim().to_string();
        if href.is_empty() || title.is_empty() {
            continue;
        }
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title,
            url: href.to_string(),
            snippet: item
                .select(&snippet_sel)
                .next()
                .map(|e| e.text().collect::<String>().trim().to_string())
                .unwrap_or_default(),
            published_date: None,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

pub struct MarginaliaEngine {
    client: EngineClient,
    timeout: Duration,
    api_key: Option<String>,
}

impl MarginaliaEngine {
    pub fn new(client: EngineClient, timeout: Duration, api_key: Option<String>) -> Self {
        Self {
            client,
            timeout,
            api_key,
        }
    }
}

impl std::fmt::Debug for MarginaliaEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MarginaliaEngine")
    }
}

impl Engine for MarginaliaEngine {
    fn name(&self) -> &'static str {
        "marginalia"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let mut url = format!(
                "https://api2.marginalia-search.com/search?query={}&count={}",
                encode(&query.query),
                query.max_results
            );
            if let Some(key) = &self.api_key {
                url.push_str(&format!("&key={}", encode(key)));
            }
            let response = match self
                .client
                .get(&url, &[("Accept", "application/json")])
                .await
            {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "marginalia did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("marginalia: {message}")));
                }
            };
            if response.status == 429 {
                return Err(EngineFailure::RateLimit {
                    detail: "marginalia rate-limited the shared key".to_string(),
                    retry_after_ms: None,
                });
            }
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "marginalia returned HTTP {}",
                    response.status
                )));
            }
            Ok(parse_marginalia(&response.body, query.max_results))
        })
    }
}

pub fn parse_marginalia(body: &str, max: usize) -> Vec<RawResult> {
    let Ok(payload) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let Some(items) = payload.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(max) {
        let (Some(url), Some(title)) = (
            as_str(item.get("url").unwrap_or(&Value::Null)),
            as_str(item.get("title").unwrap_or(&Value::Null)),
        ) else {
            continue;
        };
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url: url.to_string(),
            snippet: truncate(
                as_str(item.get("description").unwrap_or(&Value::Null)).unwrap_or(""),
                SNIPPET_LIMIT,
            ),
            published_date: None,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

pub struct MwmblEngine {
    client: EngineClient,
    timeout: Duration,
}

impl MwmblEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

impl std::fmt::Debug for MwmblEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MwmblEngine")
    }
}

impl Engine for MwmblEngine {
    fn name(&self) -> &'static str {
        "mwmbl"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = format!(
                "https://api.mwmbl.org/api/v1/search/?s={}",
                encode(&query.query)
            );
            let response = match self
                .client
                .get(&url, &[("Accept", "application/json")])
                .await
            {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "mwmbl did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("mwmbl: {message}")));
                }
            };
            if !(200..300).contains(&response.status) {
                if super::is_challenge_html(&response.body) {
                    return Err(EngineFailure::Challenge(
                        "mwmbl returned a captcha page".to_string(),
                    ));
                }
                return Err(EngineFailure::Error(format!(
                    "mwmbl returned HTTP {}",
                    response.status
                )));
            }
            // A list is a result list even if a snippet quotes a captcha prompt; anything
            // else is a broken answer and must count as a failure, not as "no hits".
            let Ok(payload) = serde_json::from_str::<Value>(&response.body) else {
                return Err(EngineFailure::Error(
                    "mwmbl returned a body that is not JSON".to_string(),
                ));
            };
            Ok(parse_mwmbl(&payload, query.max_results))
        })
    }
}

/// mwmbl's fields are arrays of `{value, is_bold}` segments, so a title is the segments
/// joined — dropping them loses the words the engine highlighted, which are the query.
pub fn parse_mwmbl(payload: &Value, max: usize) -> Vec<RawResult> {
    let Some(items) = payload.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter() {
        if out.len() >= max {
            break;
        }
        let Some(url) = as_str(item.get("url").unwrap_or(&Value::Null)) else {
            continue;
        };
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            continue;
        }
        let title = join_segments(item.get("title"));
        if title.is_empty() {
            continue;
        }
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title,
            url: url.to_string(),
            snippet: truncate(&join_segments(item.get("extract")), SNIPPET_LIMIT),
            published_date: None,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

fn join_segments(field: Option<&Value>) -> String {
    let Some(segments) = field.and_then(Value::as_array) else {
        return String::new();
    };
    segments
        .iter()
        .filter_map(|s| s.get("value").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string()
}

fn encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ------------------------------------------------------------------------------- Brave

/// Brave's web endpoint, which exists only with a subscription key.
pub struct BraveEngine {
    client: EngineClient,
    timeout: Duration,
    api_key: String,
}

impl BraveEngine {
    pub fn new(client: EngineClient, timeout: Duration, api_key: impl Into<String>) -> Self {
        Self {
            client,
            timeout,
            api_key: api_key.into(),
        }
    }
}

impl std::fmt::Debug for BraveEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BraveEngine")
    }
}

impl Engine for BraveEngine {
    fn name(&self) -> &'static str {
        "brave"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let mut url = format!(
                "https://api.search.brave.com/res/v1/web/search?q={}&count={}",
                encode(&query.query),
                query.max_results.min(20)
            );
            if let Some(lang) = query.language.as_deref() {
                let lang: String = lang.chars().take(2).collect::<String>().to_lowercase();
                if !lang.is_empty() {
                    url.push_str(&format!("&search_lang={}", encode(&lang)));
                }
            }
            if let Some(country) = query.country.as_deref() {
                url.push_str(&format!("&country={}", encode(&country.to_uppercase())));
            }
            let response = match self
                .client
                .get(
                    &url,
                    &[
                        ("X-Subscription-Token", self.api_key.as_str()),
                        ("Accept", "application/json"),
                    ],
                )
                .await
            {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "brave did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("brave: {message}")));
                }
            };
            if response.status == 401 || response.status == 403 {
                return Err(EngineFailure::Error(
                    "brave rejected the subscription token".to_string(),
                ));
            }
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "brave returned HTTP {}",
                    response.status
                )));
            }
            Ok(parse_brave(&response.body, query.max_results))
        })
    }
}

pub fn parse_brave(body: &str, max: usize) -> Vec<RawResult> {
    let Ok(payload) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let Some(items) = payload
        .get("web")
        .and_then(|w| w.get("results"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(max) {
        let (Some(url), Some(title)) = (
            as_str(item.get("url").unwrap_or(&Value::Null)),
            as_str(item.get("title").unwrap_or(&Value::Null)),
        ) else {
            continue;
        };
        out.push(RawResult {
            // Brave's web results often carry a thumbnail; it is not an image result, so
            // it stays in the thumbnail field and never populates `images[]`.
            image_url: None,
            thumbnail_url: item
                .get("thumbnail")
                .and_then(|t| t.get("src").or_else(|| t.get("original")))
                .and_then(Value::as_str)
                .map(str::to_string),
            width: None,
            height: None,
            title: title.to_string(),
            url: url.to_string(),
            snippet: truncate(
                as_str(item.get("description").unwrap_or(&Value::Null)).unwrap_or(""),
                SNIPPET_LIMIT,
            ),
            published_date: item
                .get("page_age")
                .or_else(|| item.get("age"))
                .and_then(Value::as_str)
                .and_then(|raw| raw.split('T').next().map(|d| format!("{d}T00:00:00.000Z"))),
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mojeek_reads_its_two_result_containers() {
        let html = r#"<html><body>
            <ul class="results-standard">
              <li><h2><a class="title" href="https://example.com/a">First</a></h2>
                  <p class="s">First snippet</p></li>
            </ul>
            <div class="results"><div class="result">
              <h2><a href="https://example.com/b">Second</a></h2>
              <div class="description">Second snippet</div></div></div>
        </body></html>"#;
        let results = parse_mojeek(html, 10);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "First");
        assert_eq!(results[0].snippet, "First snippet");
        assert_eq!(results[1].url, "https://example.com/b");
    }

    #[test]
    fn a_marginalia_result_maps_by_url_and_title() {
        let body = r#"{"results":[{"url":"https://small.example/a","title":"A small page","description":"d"}]}"#;
        let results = parse_marginalia(body, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].url, "https://small.example/a");
        assert_eq!(results[0].snippet, "d");
    }

    #[test]
    fn mwmbl_segments_are_joined_not_dropped() {
        let payload: Value = serde_json::from_str(
            r#"[{"url":"https://example.com/a",
                 "title":[{"value":"Rust","is_bold":true},{"value":"async","is_bold":false}],
                 "extract":[{"value":"about","is_bold":false},{"value":"tokio","is_bold":true}]}]"#,
        )
        .unwrap();
        let results = parse_mwmbl(&payload, 10);
        assert_eq!(results[0].title, "Rust async");
        assert_eq!(results[0].snippet, "about tokio");
    }

    #[test]
    fn a_mwmbl_item_without_a_host_is_skipped() {
        let payload: Value = serde_json::from_str(
            r#"[{"url":"/relative","title":[{"value":"x"}]},{"url":"https://e.com/b","title":[{"value":"y"}]}]"#,
        )
        .unwrap();
        let results = parse_mwmbl(&payload, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].url, "https://e.com/b");
    }

    #[test]
    fn a_brave_web_result_is_a_page_not_an_image() {
        let body = r#"{"web":{"results":[{"title":"T","url":"https://e.com/p","description":"d",
            "page_age":"2026-01-02T10:00:00","thumbnail":{"src":"https://e.com/t.jpg"}}]}}"#;
        let results = parse_brave(body, 10);
        assert_eq!(results[0].url, "https://e.com/p");
        assert_eq!(
            results[0].image_url, None,
            "a web thumbnail must not make this an image result"
        );
        assert_eq!(
            results[0].thumbnail_url.as_deref(),
            Some("https://e.com/t.jpg")
        );
        assert_eq!(
            results[0].published_date.as_deref(),
            Some("2026-01-02T00:00:00.000Z")
        );
    }

    #[test]
    fn malformed_bodies_are_empty() {
        assert!(parse_mojeek("<html></html>", 10).is_empty());
        assert!(parse_marginalia("nope", 10).is_empty());
        assert!(parse_mwmbl(&Value::Null, 10).is_empty());
    }
}
