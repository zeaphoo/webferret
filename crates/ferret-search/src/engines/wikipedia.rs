//! Wikipedia, via MediaWiki's `opensearch` API.
//!
//! The cheapest useful engine in the pool: a JSON API with no key, no anti-bot
//! layer and a fixed response shape. That matters more than it looks — on a host
//! where DuckDuckGo is captcha'd and Bing serves unrelated pages, this is the one
//! engine that still answers honestly.
//!
//! Its role in ranking is deliberately low-weight. It returns encyclopedic
//! entries, which are authoritative for "what is X" and useless for "how do I fix
//! X"; the weight says so rather than a special case in the fusion code.

use serde_json::Value;

use crate::client::{ClientError, EngineClient};
use crate::engine::{Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult};

#[derive(Debug)]
pub struct WikipediaEngine {
    client: EngineClient,
}

impl WikipediaEngine {
    pub fn new(client: EngineClient) -> Self {
        Self { client }
    }

    fn endpoint(language: Option<&str>, query: &str, limit: usize) -> String {
        // MediaWiki wants a two-letter code; anything longer is not a language
        // prefix it accepts.
        let lang = language
            .map(|l| l.split(['-', '_']).next().unwrap_or(l))
            .filter(|l| l.len() == 2)
            .unwrap_or("en")
            .to_ascii_lowercase();
        format!(
            "https://{lang}.wikipedia.org/w/api.php?action=opensearch&format=json&namespace=0&limit={}&search={}",
            limit.clamp(1, 20),
            percent_encode(query)
        )
    }
}

impl Engine for WikipediaEngine {
    fn name(&self) -> &'static str {
        "wikipedia"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move {
            self.client.prepare().await;
        })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = Self::endpoint(query.language.as_deref(), &query.query, query.max_results);

            // The client already carries a policy-compliant agent; overriding it here
            // with a bare product token is what got this endpoint a 403.
            //
            // This engine deliberately runs on the plain client even though the
            // roster hands every adapter the same type: Wikimedia publishes a UA
            // policy and serves a public API, so impersonating a browser to call it
            // would be a needless lie that its own policy asks against.
            let response = self
                .client
                .get(&url, &[("Accept", "application/json")])
                .await
                .map_err(|e| match e {
                    ClientError::Timeout => EngineFailure::Timeout("wikipedia timed out".into()),
                    ClientError::Transport(message) => {
                        EngineFailure::Error(format!("wikipedia: {message}"))
                    }
                })?;

            if response.status == 429 {
                return Err(EngineFailure::RateLimit {
                    detail: "wikipedia returned 429".to_string(),
                    retry_after_ms: response
                        .header("retry-after")
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(|s| s * 1000),
                });
            }
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "wikipedia returned HTTP {}",
                    response.status
                )));
            }

            let body: Value = serde_json::from_str(&response.body).map_err(|e| {
                EngineFailure::Error(format!("wikipedia returned invalid JSON: {e}"))
            })?;

            Ok(parse_results(&body, query.max_results))
        })
    }
}

/// Parse the `opensearch` 4-tuple: `[query, titles[], snippets[], urls[]]`.
///
/// Indexed positionally. A shorter or differently-shaped payload yields no
/// results rather than an error: MediaWiki changing its response would be a
/// contract break, but an empty answer is a better failure than an exception on
/// every query.
pub fn parse_results(body: &Value, max_results: usize) -> Vec<RawResult> {
    let Some(items) = body.as_array().filter(|a| a.len() >= 4) else {
        return Vec::new();
    };
    let titles = items[1].as_array();
    let snippets = items[2].as_array();
    let urls = items[3].as_array();
    let (Some(titles), Some(urls)) = (titles, urls) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for (i, (title, url)) in titles.iter().zip(urls).enumerate() {
        if out.len() >= max_results {
            break;
        }
        let (Some(title), Some(url)) = (title.as_str(), url.as_str()) else {
            continue;
        };
        if title.is_empty() || url.is_empty() {
            continue;
        }
        let snippet = snippets
            .and_then(|s| s.get(i))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url: url.to_string(),
            snippet,
            published_date: None,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

fn percent_encode(raw: &str) -> String {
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
    use serde_json::json;

    fn fixture() -> Value {
        json!([
            "rust ownership",
            [
                "Ownership (computer science)",
                "Rust (programming language)"
            ],
            [
                "In computer science, ownership is a concept...",
                "Rust is a general-purpose programming language..."
            ],
            [
                "https://en.wikipedia.org/wiki/Ownership_(computer_science)",
                "https://en.wikipedia.org/wiki/Rust_(programming_language)"
            ]
        ])
    }

    #[test]
    fn parses_the_four_tuple() {
        let results = parse_results(&fixture(), 10);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Ownership (computer science)");
        assert!(results[0].url.contains("Ownership_(computer_science)"));
        assert!(!results[0].snippet.is_empty());
        assert_eq!(results[0].rank, 1);
        assert_eq!(results[1].rank, 2);
    }

    #[test]
    fn respects_max_results() {
        assert_eq!(parse_results(&fixture(), 1).len(), 1);
    }

    #[test]
    fn a_malformed_payload_yields_no_results_instead_of_an_error() {
        assert!(parse_results(&json!([]), 10).is_empty());
        assert!(parse_results(&json!(["only-a-query"]), 10).is_empty());
        assert!(parse_results(&json!({"not": "an array"}), 10).is_empty());
        assert!(parse_results(&json!(["q", ["t"], ["s"], "not-an-array"]), 10).is_empty());
    }

    #[test]
    fn empty_entries_are_skipped() {
        let body = json!(["q", ["", "Real"], ["", "snippet"], ["", "https://x/Real"]]);
        let results = parse_results(&body, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Real");
    }

    #[test]
    fn a_missing_snippet_still_yields_a_result() {
        let body = json!(["q", ["Only"], [], ["https://x/Only"]]);
        let results = parse_results(&body, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].snippet, "");
    }

    #[test]
    fn the_endpoint_uses_a_two_letter_language() {
        let url = WikipediaEngine::endpoint(Some("pt-BR"), "ownership", 5);
        assert!(url.starts_with("https://pt.wikipedia.org/"), "{url}");
        assert!(url.contains("limit=5"));

        let fallback = WikipediaEngine::endpoint(Some("english"), "x", 5);
        assert!(
            fallback.starts_with("https://en.wikipedia.org/"),
            "{fallback}"
        );
    }

    #[test]
    fn the_limit_is_clamped_to_mediawikis_range() {
        assert!(WikipediaEngine::endpoint(None, "x", 0).contains("limit=1"));
        assert!(WikipediaEngine::endpoint(None, "x", 999).contains("limit=20"));
    }

    #[test]
    fn the_query_is_percent_encoded() {
        let url = WikipediaEngine::endpoint(None, "rust & ownership", 5);
        assert!(url.contains("rust+%26+ownership"), "{url}");
    }
}
