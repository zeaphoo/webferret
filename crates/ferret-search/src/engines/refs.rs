//! MDN: the reference documentation for the web platform.
//!
//! The `docs` vertical's primary engine and a secondary in `code`. Its search endpoint
//! answers with `mdn_url` as a site-relative path, so the adapter has to make it absolute
//! — returning `/en-US/docs/…` to a caller who expects a URL is the kind of small wrongness
//! that ends up as a navigation failure at the far end.

use std::time::Duration;

use serde_json::Value;

use super::json::as_str;
use crate::client::{ClientError, EngineClient};
use crate::engine::{Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult};

const MDN_HOST: &str = "https://developer.mozilla.org";

pub struct MdnEngine {
    client: EngineClient,
    timeout: Duration,
}

impl MdnEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

impl std::fmt::Debug for MdnEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MdnEngine")
    }
}

impl Engine for MdnEngine {
    fn name(&self) -> &'static str {
        "mdn"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = format!(
                "{MDN_HOST}/api/v1/search?q={}&locale=en-US&size={}",
                encode(&query.query),
                query.max_results
            );
            let response = match self
                .client
                .get(&url, &[("Accept", "application/json")])
                .await
            {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "mdn did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("mdn: {message}")));
                }
            };
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "mdn returned HTTP {}",
                    response.status
                )));
            }
            let payload: Value = serde_json::from_str(&response.body)
                .map_err(|e| EngineFailure::Error(format!("mdn payload: {e}")))?;
            Ok(parse_documents(&payload, query.max_results))
        })
    }
}

pub fn parse_documents(payload: &Value, max: usize) -> Vec<RawResult> {
    let docs = payload
        .get("documents")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut out = Vec::new();
    for doc in docs.iter().take(max) {
        let title = as_str(doc.get("title").unwrap_or(&Value::Null));
        let path = as_str(doc.get("mdn_url").unwrap_or(&Value::Null));
        let (Some(title), Some(path)) = (title, path) else {
            continue;
        };
        let url = if path.starts_with("http") {
            path.to_string()
        } else {
            format!("{MDN_HOST}{path}")
        };
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url,
            snippet: as_str(doc.get("summary").unwrap_or(&Value::Null))
                .unwrap_or("")
                .to_string(),
            published_date: None,
            rank: (out.len() + 1) as u32,
        });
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
    fn a_relative_document_path_is_made_absolute() {
        let payload: Value = serde_json::from_str(
            r#"{"documents":[{"title":"Array.prototype.map()","mdn_url":"/en-US/docs/Web/JavaScript/Reference/Global_Objects/Array/map","summary":"Creates a new array."}]}"#,
        )
        .unwrap();
        let results = parse_documents(&payload, 10);
        assert_eq!(
            results[0].url,
            "https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Array/map"
        );
        assert_eq!(results[0].snippet, "Creates a new array.");
    }

    #[test]
    fn an_absolute_path_is_left_alone() {
        let payload: Value = serde_json::from_str(
            r#"{"documents":[{"title":"T","mdn_url":"https://developer.mozilla.org/x"}]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_documents(&payload, 10)[0].url,
            "https://developer.mozilla.org/x"
        );
    }

    #[test]
    fn a_document_without_a_url_is_skipped() {
        let payload: Value = serde_json::from_str(r#"{"documents":[{"title":"orphan"}]}"#).unwrap();
        assert!(parse_documents(&payload, 10).is_empty());
    }
}
