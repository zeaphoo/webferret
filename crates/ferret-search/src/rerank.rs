//! Opt-in reranking: reorder a fused result set with a caller-configured model service.
//!
//! Off by default. `FERRET_RERANK_API_BASE` points at a Cohere-style `POST <base>/rerank` endpoint;
//! with it unset, fusion order is the answer and nothing here runs. That default is the product's:
//! the keyless install must not depend on a model, and the response must not imply one.
//!
//! `docs/spec/rerank.md` is the written form.

use std::collections::HashSet;
use std::time::Duration;

use ferret_config::Config;
use ferret_http::HttpClient;
use serde_json::{Value, json};
use tokio::time::timeout;

/// One document's score, as the service reported it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scored {
    pub index: usize,
    pub score: f64,
}

/// A configured reranking service.
#[derive(Clone)]
pub struct RerankClient {
    http: HttpClient,
    url: String,
    model: String,
    api_key: Option<String>,
    timeout: Duration,
}

impl std::fmt::Debug for RerankClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The key is a credential; it never reaches a log line through a Debug print.
        f.debug_struct("RerankClient")
            .field("url", &self.url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl RerankClient {
    /// Build one from configuration, or `None` when no endpoint is configured.
    pub fn from_config(cfg: &Config) -> Option<Self> {
        let base = cfg.rerank_api_base.as_deref()?.trim().trim_end_matches('/');
        if base.is_empty() {
            return None;
        }
        let http = HttpClient::new(cfg).ok()?;
        Some(Self {
            http,
            url: format!("{base}/rerank"),
            model: cfg.rerank_model.clone(),
            api_key: cfg.rerank_api_key.clone(),
            timeout: Duration::from_millis(cfg.http_timeout_ms),
        })
    }

    /// Score `documents` against `query`, best first, at most `top_n` results.
    ///
    /// Every malformed answer is an error rather than a partial ranking: a reranker that returned
    /// an out-of-range index or a duplicate is not a reranker whose order can be trusted, and the
    /// caller's fallback is the fusion order it already had.
    pub async fn rerank(
        &self,
        query: &str,
        documents: &[String],
        top_n: usize,
    ) -> Result<Vec<Scored>, String> {
        if documents.is_empty() || top_n == 0 {
            return Ok(Vec::new());
        }
        let wanted = top_n.min(documents.len());
        let body = json!({
            "model": self.model,
            "query": query,
            "documents": documents,
            "top_n": wanted,
        });
        let authorization = self.api_key.as_ref().map(|key| format!("Bearer {key}"));
        let mut headers: Vec<(&str, &str)> = Vec::new();
        if let Some(value) = authorization.as_deref() {
            headers.push(("Authorization", value));
        }

        let response = timeout(
            self.timeout,
            self.http.post_json(&self.url, &body, &headers),
        )
        .await
        .map_err(|_| {
            format!(
                "rerank request timed out after {}ms",
                self.timeout.as_millis()
            )
        })?
        .map_err(|error| format!("rerank request failed: {error}"))?;
        if !(200..300).contains(&response.status) {
            return Err(format!("rerank HTTP {}", response.status));
        }
        let payload: Value = serde_json::from_str(&response.text())
            .map_err(|error| format!("rerank returned invalid JSON: {error}"))?;
        let results = payload
            .get("results")
            .and_then(Value::as_array)
            .ok_or_else(|| "rerank response must contain a results array".to_string())?;

        // Some servers ignore `top_n` and score every document, so only too few is an error.
        if results.len() < wanted {
            return Err(format!(
                "rerank returned {} results for {} documents",
                results.len(),
                wanted
            ));
        }
        let mut seen: HashSet<usize> = HashSet::new();
        let mut scored: Vec<Scored> = Vec::with_capacity(results.len());
        for item in results {
            let index = item
                .get("index")
                .and_then(Value::as_u64)
                .map(|index| index as usize)
                .ok_or_else(|| "rerank result is missing a valid index".to_string())?;
            if index >= documents.len() {
                return Err(format!("rerank returned out-of-range index {index}"));
            }
            if !seen.insert(index) {
                return Err(format!("rerank returned duplicate index {index}"));
            }
            let score = item
                .get("relevance_score")
                .or_else(|| item.get("score"))
                .and_then(Value::as_f64)
                .filter(|score| score.is_finite())
                .ok_or_else(|| "rerank result is missing a finite score".to_string())?;
            scored.push(Scored { index, score });
        }
        scored.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        scored.truncate(wanted);
        Ok(scored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    /// A loopback service that answers every POST with `body` and records how many requests and
    /// whether an Authorization header arrived.
    fn serve(body: &'static str, require_auth: bool) -> (SocketAddr, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&requests);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let counter = Arc::clone(&counter);
                thread::spawn(move || {
                    let mut stream = stream;
                    let mut buf = [0u8; 16384];
                    let read = stream.read(&mut buf).unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..read]);
                    counter.fetch_add(1, Ordering::Relaxed);
                    let authorized = request
                        .lines()
                        .any(|line| line.eq_ignore_ascii_case("authorization: bearer test-key"));
                    if require_auth && !authorized {
                        let _ = stream.write_all(
                            b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                        return;
                    }
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                });
            }
        });
        (addr, requests)
    }

    fn config(addr: SocketAddr, threshold: f64) -> Config {
        Config {
            data_dir: std::env::temp_dir().join(format!(
                "ferret-rerank-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )),
            rerank_api_base: Some(format!("http://{addr}")),
            rerank_api_key: Some("test-key".into()),
            rerank_model: "test-model".into(),
            relevance_threshold: threshold,
            ..Config::default()
        }
    }

    fn documents() -> Vec<String> {
        vec!["a".to_string(), "b".to_string(), "c".to_string()]
    }

    #[tokio::test]
    async fn scores_are_ordered_best_first_and_the_key_is_sent() {
        let (addr, requests) = serve(
            r#"{"results":[{"index":2,"relevance_score":0.91},{"index":0,"score":0.42},{"index":1,"relevance_score":0.13}]}"#,
            true,
        );
        let client = RerankClient::from_config(&config(addr, 0.0)).expect("configured");
        let scored = client.rerank("q", &documents(), 3).await.unwrap();
        assert_eq!(
            scored,
            vec![
                Scored {
                    index: 2,
                    score: 0.91
                },
                Scored {
                    index: 0,
                    score: 0.42
                },
                Scored {
                    index: 1,
                    score: 0.13
                },
            ]
        );
        assert_eq!(requests.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn malformed_answers_are_errors_not_partial_rankings() {
        for body in [
            r#"{"results":[{"index":9,"score":0.5}]}"#,
            r#"{"results":[{"index":0,"score":0.5},{"index":0,"score":0.4}]}"#,
            r#"{"results":[{"index":0},{"index":1}]}"#,
            r#"{"results":[{"index":0,"score":0.5}]}"#,
            r#"{"nope":[]}"#,
        ] {
            let (addr, _) = serve(body, false);
            let client = RerankClient::from_config(&config(addr, 0.0)).expect("configured");
            assert!(
                client.rerank("q", &documents(), 2).await.is_err(),
                "accepted {body}"
            );
        }
    }

    #[tokio::test]
    async fn a_non_2xx_is_an_error() {
        let (addr, _) = serve(r#"{"results":[]}"#, true);
        let mut cfg = config(addr, 0.0);
        cfg.rerank_api_key = None;
        let client = RerankClient::from_config(&cfg).expect("configured");
        let error = client.rerank("q", &documents(), 1).await.unwrap_err();
        assert!(error.contains("401"), "{error}");
    }

    #[test]
    fn no_endpoint_means_no_client() {
        let cfg = Config::default();
        assert!(RerankClient::from_config(&cfg).is_none());
    }

    #[test]
    fn debug_never_prints_the_key() {
        let (addr, _) = serve(r#"{"results":[]}"#, false);
        let client = RerankClient::from_config(&config(addr, 0.0)).expect("configured");
        let printed = format!("{client:?}");
        assert!(printed.contains("redacted"), "{printed}");
        assert!(!printed.contains("test-key"), "{printed}");
    }
}
