//! crates.io: the Rust package registry's own search.
//!
//! The registry's metadata is the canonical answer to "what is this crate", which no web
//! engine can be. Its crawler policy also requires a user agent that identifies the
//! calling application, so this adapter sends an explicit one rather than the shared
//! default — a generic browser UA risks a block, and a block here would look like a
//! broken vertical.

use std::time::Duration;

use serde_json::Value;

use super::json::{as_str, as_u64, truncate};
use crate::client::{ClientError, EngineClient};
use crate::engine::{Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult};

pub struct CratesIoEngine {
    client: EngineClient,
    timeout: Duration,
    user_agent: String,
}

impl CratesIoEngine {
    pub fn new(client: EngineClient, timeout: Duration, user_agent: impl Into<String>) -> Self {
        Self {
            client,
            timeout,
            user_agent: user_agent.into(),
        }
    }
}

impl std::fmt::Debug for CratesIoEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CratesIoEngine")
    }
}

impl Engine for CratesIoEngine {
    fn name(&self) -> &'static str {
        "crates-io"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = format!(
                "https://crates.io/api/v1/crates?q={}&per_page={}",
                encode(&query.query),
                query.max_results
            );
            let headers = [
                ("User-Agent", self.user_agent.as_str()),
                ("Accept", "application/json"),
            ];
            let response = match self.client.get(&url, &headers).await {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "crates-io did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("crates-io: {message}")));
                }
            };
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "crates-io returned HTTP {}",
                    response.status
                )));
            }
            let payload: Value = serde_json::from_str(&response.body)
                .map_err(|e| EngineFailure::Error(format!("crates-io payload: {e}")))?;
            Ok(parse_crates(&payload, query.max_results))
        })
    }
}

pub fn parse_crates(payload: &Value, max: usize) -> Vec<RawResult> {
    let crates = payload
        .get("crates")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut out = Vec::new();
    for entry in crates.iter().take(max) {
        let Some(name) = as_str(entry.get("name").unwrap_or(&Value::Null)) else {
            continue;
        };
        let description = as_str(entry.get("description").unwrap_or(&Value::Null)).unwrap_or("");
        let downloads = as_u64(entry.get("downloads").unwrap_or(&Value::Null)).unwrap_or(0);
        let version = as_str(entry.get("max_version").unwrap_or(&Value::Null)).unwrap_or("");
        // The version and the download count go into the snippet because they are what
        // tells two crates with the same description apart.
        let mut parts = vec![description.to_string()];
        if !version.is_empty() {
            parts.push(format!("v{version}"));
        }
        parts.push(format!("{downloads} downloads"));
        let snippet = parts
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: name.to_string(),
            url: format!("https://crates.io/crates/{name}"),
            snippet: truncate(&snippet, 300),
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
    fn a_crate_becomes_a_registry_link() {
        let payload: Value = serde_json::from_str(
            r#"{"crates":[{"name":"tokio","description":"An async runtime","max_version":"1.40.0","downloads":250000000}]}"#,
        )
        .unwrap();
        let results = parse_crates(&payload, 10);
        assert_eq!(results[0].title, "tokio");
        assert_eq!(results[0].url, "https://crates.io/crates/tokio");
        assert_eq!(
            results[0].snippet,
            "An async runtime · v1.40.0 · 250000000 downloads"
        );
    }

    #[test]
    fn a_crate_without_a_version_still_maps() {
        let payload: Value =
            serde_json::from_str(r#"{"crates":[{"name":"x","description":"d"}]}"#).unwrap();
        assert_eq!(parse_crates(&payload, 10)[0].snippet, "d · 0 downloads");
    }

    #[test]
    fn an_empty_registry_answer_is_empty() {
        let payload: Value = serde_json::from_str(r#"{"crates":[]}"#).unwrap();
        assert!(parse_crates(&payload, 10).is_empty());
    }
}
