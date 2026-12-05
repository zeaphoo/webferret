//! Image search.
//!
//! A result from these engines is not a page: `url` is the page the picture was found on,
//! `image_url` is the asset itself, and the dimensions describe the asset. The payload has
//! a separate `images[]` array for exactly this shape.
//!
//! # Why `ddg-image` does not use the browser-shaped session
//!
//! It is the one engine in the roster that must go over the plain client. The reference
//! measured it: the token bootstrap page and `i.js` answered 4 of 4 queries on a plain
//! request, while every browser identity tried on an engine session got a 202 challenge
//! from `i.js`.
//!
//! That is the reverse of the general engines, and it is the useful lesson: "what a real
//! browser does" is not a property of the client but of the pair (client, origin). The
//! adapter asks for the plain client explicitly rather than inheriting the session, and the
//! next person to make the two consistent would break it.

use std::time::Duration;

use serde_json::Value;

use super::json::{as_str, as_u64, text_at, truncate};
use crate::client::{ClientError, EngineClient};
use crate::engine::{Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult};

const SNIPPET_LIMIT: usize = 200;

/// DuckDuckGo's image search, zero-key: a vqd token from a search page, then `i.js`.
pub struct DdgImageEngine {
    client: EngineClient,
    timeout: Duration,
}

impl DdgImageEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

impl std::fmt::Debug for DdgImageEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DdgImageEngine")
    }
}

impl Engine for DdgImageEngine {
    fn name(&self) -> &'static str {
        "ddg-image"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let bootstrap_url = format!(
                "https://duckduckgo.com/?q={}&iax=images&ia=images",
                encode(&query.query)
            );
            let bootstrap = match self
                .client
                .get(&bootstrap_url, &[("Accept", "text/html")])
                .await
            {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "ddg-image bootstrap did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!(
                        "ddg-image bootstrap: {message}"
                    )));
                }
            };
            if !(200..300).contains(&bootstrap.status) {
                return Err(EngineFailure::Error(format!(
                    "ddg-image bootstrap returned HTTP {}",
                    bootstrap.status
                )));
            }
            let Some(vqd) = extract_vqd(&bootstrap.body) else {
                // A missing token is a hard failure, not an empty result: without it the
                // JSON endpoint is unreachable, and reporting "no images" would hide that.
                return Err(EngineFailure::Error(
                    "ddg-image bootstrap carried no vqd token".to_string(),
                ));
            };

            let lang: String = query
                .language
                .as_deref()
                .unwrap_or("en")
                .chars()
                .take(2)
                .collect::<String>()
                .to_lowercase();
            let region = match query.country.as_deref() {
                Some(country) => format!("{}-{}", country.to_lowercase(), lang),
                None => "us-en".to_string(),
            };
            let url = format!(
                "https://duckduckgo.com/i.js?l={region}&o=json&q={}&vqd={}&f=,,,,,&p=1",
                encode(&query.query),
                encode(&vqd)
            );
            let response = match self
                .client
                .get(
                    &url,
                    // `i.js` checks the referer; without it the endpoint answers an HTML
                    // error page that fails to parse, which reads as "no results".
                    &[
                        ("Accept", "application/json"),
                        ("Referer", "https://duckduckgo.com/"),
                    ],
                )
                .await
            {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "ddg-image did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("ddg-image: {message}")));
                }
            };
            if response.status == 202 {
                return Err(EngineFailure::Challenge(
                    "ddg-image returned 202 challenge".to_string(),
                ));
            }
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "ddg-image returned HTTP {}",
                    response.status
                )));
            }
            Ok(parse_ddg(&response.body, query.max_results))
        })
    }
}

/// The vqd token, in either of the two shapes DDG ships.
pub fn extract_vqd(html: &str) -> Option<String> {
    for quote in ['\'', '"'] {
        let needle = format!("vqd={quote}");
        if let Some(at) = html.find(&needle) {
            let rest = &html[at + needle.len()..];
            let token: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if token.contains('-') && token.len() > 2 {
                return Some(token);
            }
        }
    }
    None
}

pub fn parse_ddg(body: &str, max: usize) -> Vec<RawResult> {
    let Ok(payload) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let Some(items) = payload.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(max) {
        let Some(image) = as_str(item.get("image").unwrap_or(&Value::Null)) else {
            continue;
        };
        let Some(source) = as_str(item.get("url").unwrap_or(&Value::Null)) else {
            continue;
        };
        let title = as_str(item.get("title").unwrap_or(&Value::Null))
            .or_else(|| as_str(item.get("source").unwrap_or(&Value::Null)))
            .unwrap_or(image);
        out.push(RawResult {
            image_url: Some(image.to_string()),
            thumbnail_url: as_str(item.get("thumbnail").unwrap_or(&Value::Null))
                .map(str::to_string),
            width: as_u64(item.get("width").unwrap_or(&Value::Null)).map(|v| v as u32),
            height: as_u64(item.get("height").unwrap_or(&Value::Null)).map(|v| v as u32),
            title: title.to_string(),
            url: source.to_string(),
            snippet: truncate(
                as_str(item.get("source").unwrap_or(&Value::Null)).unwrap_or(""),
                SNIPPET_LIMIT,
            ),
            published_date: None,
            rank: (out.len() + 1) as u32,
        });
    }
    // Dimensions travel as a pair: a single number cannot drive layout.
    for result in &mut out {
        if result.width.is_none() || result.height.is_none() {
            result.width = None;
            result.height = None;
        }
    }
    out
}

/// Brave's image endpoint, which exists only with a subscription key.
pub struct BraveImageEngine {
    client: EngineClient,
    timeout: Duration,
    api_key: String,
}

impl BraveImageEngine {
    pub fn new(client: EngineClient, timeout: Duration, api_key: impl Into<String>) -> Self {
        Self {
            client,
            timeout,
            api_key: api_key.into(),
        }
    }
}

impl std::fmt::Debug for BraveImageEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BraveImageEngine")
    }
}

impl Engine for BraveImageEngine {
    fn name(&self) -> &'static str {
        "brave-image"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let mut url = format!(
                "https://api.search.brave.com/res/v1/images/search?q={}&count={}&safesearch=moderate",
                encode(&query.query),
                query.max_results.min(100)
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
                        "brave-image did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("brave-image: {message}")));
                }
            };
            if response.status == 401 || response.status == 403 {
                return Err(EngineFailure::Error(
                    "brave-image rejected the subscription token".to_string(),
                ));
            }
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "brave-image returned HTTP {}",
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
    let Some(items) = payload.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(max) {
        let source = as_str(item.get("url").unwrap_or(&Value::Null));
        let image = text_at(item, &["properties", "url"]);
        let (Some(source), Some(image)) = (source, image) else {
            continue;
        };
        let title = as_str(item.get("title").unwrap_or(&Value::Null))
            .or_else(|| as_str(item.get("source").unwrap_or(&Value::Null)))
            .unwrap_or(image);
        out.push(RawResult {
            image_url: Some(image.to_string()),
            thumbnail_url: text_at(item, &["thumbnail", "src"])
                .or_else(|| text_at(item, &["thumbnail", "original"]))
                .map(str::to_string),
            width: as_u64(item.get("width").unwrap_or(&Value::Null)).map(|v| v as u32),
            height: as_u64(item.get("height").unwrap_or(&Value::Null)).map(|v| v as u32),
            title: title.to_string(),
            url: source.to_string(),
            snippet: truncate(
                as_str(item.get("source").unwrap_or(&Value::Null)).unwrap_or(""),
                SNIPPET_LIMIT,
            ),
            published_date: None,
            rank: (out.len() + 1) as u32,
        });
    }
    for result in &mut out {
        if result.width.is_none() || result.height.is_none() {
            result.width = None;
            result.height = None;
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_vqd_shapes_are_read() {
        assert_eq!(
            extract_vqd("<script>vqd='3-1234abcd'</script>").as_deref(),
            Some("3-1234abcd")
        );
        assert_eq!(
            extract_vqd(r#"<script>vqd="4-ab_cd-9"</script>"#).as_deref(),
            Some("4-ab_cd-9")
        );
        assert_eq!(extract_vqd("<html>no token</html>"), None);
        assert_eq!(extract_vqd("vqd=''"), None, "an empty token is not a token");
    }

    #[test]
    fn a_ddg_image_carries_the_asset_and_the_source_page() {
        let body = r#"{"results":[{"title":"A cat","image":"https://img.example/cat.jpg",
            "thumbnail":"https://img.example/cat-t.jpg","url":"https://blog.example/cats",
            "width":800,"height":600,"source":"Blog"}]}"#;
        let results = parse_ddg(body, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0].image_url.as_deref(),
            Some("https://img.example/cat.jpg")
        );
        assert_eq!(
            results[0].url, "https://blog.example/cats",
            "url is the source page"
        );
        assert_eq!(
            results[0].thumbnail_url.as_deref(),
            Some("https://img.example/cat-t.jpg")
        );
        assert_eq!(
            (results[0].width, results[0].height),
            (Some(800), Some(600))
        );
    }

    #[test]
    fn a_half_dimension_pair_is_dropped() {
        let body = r#"{"results":[{"image":"https://i.example/a.jpg","url":"https://s.example/a","width":800}]}"#;
        let results = parse_ddg(body, 10);
        assert_eq!(
            results[0].width, None,
            "a width without a height cannot drive layout"
        );
        assert_eq!(results[0].height, None);
        assert!(
            results[0].image_url.is_some(),
            "the image is still returned"
        );
    }

    #[test]
    fn an_item_without_an_asset_is_not_an_image() {
        let body = r#"{"results":[{"url":"https://s.example/a"}]}"#;
        assert!(parse_ddg(body, 10).is_empty());
    }

    #[test]
    fn a_brave_image_reads_the_nested_asset_url() {
        let body = r#"{"results":[{"title":"T","url":"https://source.example/p",
            "properties":{"url":"https://img.example/p.jpg"},
            "thumbnail":{"src":"https://img.example/p-t.jpg"},"width":1200,"height":800,
            "source":"Src"}]}"#;
        let results = parse_brave(body, 10);
        assert_eq!(
            results[0].image_url.as_deref(),
            Some("https://img.example/p.jpg")
        );
        assert_eq!(
            results[0].thumbnail_url.as_deref(),
            Some("https://img.example/p-t.jpg")
        );
        assert_eq!(results[0].url, "https://source.example/p");
    }

    #[test]
    fn a_malformed_payload_is_empty_not_fatal() {
        assert!(parse_ddg("not json", 10).is_empty());
        assert!(parse_brave("[]", 10).is_empty());
    }
}
