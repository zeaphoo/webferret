//! The OpenAI-compatible embedding adapter.
//!
//! `POST <base>/embeddings` with `{model, input: [..]}`; the answer carries one vector per input in
//! `data[].embedding`, with an optional `index`. Every rule below is an error, because a partial
//! batch is not a batch:
//!
//! - a missing `data` array, or a count that differs from the inputs;
//! - a non-integer, negative, out-of-range or duplicated index;
//! - a vector that is not an array, has the wrong width, or holds a non-finite value;
//! - a non-2xx status, invalid JSON, or a timeout.
//!
//! An omitted `index` is read in array order: for a full batch that is the same contract, and some
//! servers omit it.

use std::time::Duration;

use ferret_config::Config;
use ferret_http::HttpClient;
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::MAX_TEXT_CHARS;

/// How many inputs go in one request. Small enough that a local server behind the endpoint is not
/// flooded, large enough that a page-per-request crawl is not dominated by round trips.
const BATCH: usize = 32;

/// A configured embedding service.
#[derive(Clone)]
pub struct EmbeddingClient {
    http: HttpClient,
    url: String,
    model: String,
    dimensions: usize,
    api_key: Option<String>,
    timeout: Duration,
}

impl std::fmt::Debug for EmbeddingClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The key is a credential; it never reaches a log line through a Debug print.
        f.debug_struct("EmbeddingClient")
            .field("url", &self.url)
            .field("model", &self.model)
            .field("dimensions", &self.dimensions)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl EmbeddingClient {
    /// Build one from configuration, or `None` when no endpoint is configured.
    pub fn from_config(cfg: &Config) -> Option<Self> {
        let base = cfg.embed_api_base.as_deref()?.trim().trim_end_matches('/');
        if base.is_empty() {
            return None;
        }
        let http = HttpClient::new(cfg).ok()?;
        Some(Self {
            http,
            url: format!("{base}/embeddings"),
            model: cfg.embed_model.clone(),
            dimensions: cfg.embed_dimensions,
            api_key: cfg.embed_api_key.clone(),
            timeout: Duration::from_millis(cfg.http_timeout_ms),
        })
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn dimensions(&self) -> usize {
        self.dimensions
    }

    /// The provenance id stored with every vector: the model **and** the endpoint.
    ///
    /// Two services can serve the same model name with different weights, and a vector from one is
    /// not comparable with a vector from the other. Including the endpoint keeps those spaces apart
    /// even when the name is identical.
    pub fn model_id(&self) -> String {
        format!("{} @ {}", self.model, self.url)
    }

    /// Embed `inputs`, in order, one vector each.
    pub async fn embed(&self, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let mut vectors = Vec::with_capacity(inputs.len());
        for chunk in inputs.chunks(BATCH) {
            vectors.extend(self.embed_batch(chunk).await?);
        }
        Ok(vectors)
    }

    async fn embed_batch(&self, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        let trimmed: Vec<&str> = inputs.iter().map(|input| trim(input)).collect();
        let body = json!({ "model": self.model, "input": trimmed });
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
                "embedding request timed out after {}ms",
                self.timeout.as_millis()
            )
        })?
        .map_err(|error| format!("embedding request failed: {error}"))?;
        if !(200..300).contains(&response.status) {
            return Err(format!("embedding HTTP {}", response.status));
        }
        let payload: Value = serde_json::from_str(&response.text())
            .map_err(|error| format!("embedding returned invalid JSON: {error}"))?;
        let data = payload
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| "embedding response must contain a data array".to_string())?;
        if data.len() != inputs.len() {
            return Err(format!(
                "embedding returned {} vectors for {} inputs",
                data.len(),
                inputs.len()
            ));
        }

        let mut ordered: Vec<Option<Vec<f32>>> = vec![None; inputs.len()];
        for (position, item) in data.iter().enumerate() {
            let slot = match item.get("index") {
                None | Some(Value::Null) => position,
                Some(value) => value
                    .as_u64()
                    .filter(|index| *index < inputs.len() as u64)
                    .ok_or_else(|| format!("embedding returned an out-of-range index: {value}"))?
                    as usize,
            };
            if ordered[slot].is_some() {
                return Err(format!("embedding returned a duplicate index: {slot}"));
            }
            let embedding = item
                .get("embedding")
                .and_then(Value::as_array)
                .ok_or_else(|| "embedding item must carry an embedding array".to_string())?;
            if embedding.len() != self.dimensions {
                return Err(format!(
                    "embedding has {} dimensions; this install expects {}",
                    embedding.len(),
                    self.dimensions
                ));
            }
            let mut vector = Vec::with_capacity(embedding.len());
            for value in embedding {
                let number = value
                    .as_f64()
                    .filter(|number| number.is_finite())
                    .ok_or_else(|| "embedding contains a non-finite value".to_string())?;
                vector.push(number as f32);
            }
            ordered[slot] = Some(vector);
        }
        // The count matched, and every slot is filled or a duplicate would have been caught. A
        // missing slot means the answer was not the batch that was asked for.
        ordered
            .into_iter()
            .map(|vector| vector.ok_or_else(|| "embedding left an input unscored".to_string()))
            .collect()
    }
}

/// Bound one input, on a character boundary.
fn trim(input: &str) -> &str {
    if input.len() <= MAX_TEXT_CHARS {
        return input;
    }
    let mut end = MAX_TEXT_CHARS;
    while !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    /// A loopback service that answers every POST with `body`.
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
                    let mut buf = [0u8; 65536];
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

    fn config(addr: SocketAddr) -> Config {
        Config {
            data_dir: std::env::temp_dir().join(format!(
                "ferret-embed-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )),
            embed_api_base: Some(format!("http://{addr}")),
            embed_api_key: Some("test-key".into()),
            embed_model: "test-model".into(),
            embed_dimensions: 2,
            ..Config::default()
        }
    }

    fn inputs() -> Vec<String> {
        vec!["a".to_string(), "b".to_string()]
    }

    #[tokio::test]
    async fn vectors_come_back_in_input_order() {
        // The second vector is listed first and named by index; order is the index, not the array.
        let (addr, requests) = serve(
            r#"{"data":[{"index":1,"embedding":[0.0,1.0]},{"index":0,"embedding":[1.0,0.0]}]}"#,
            true,
        );
        let client = EmbeddingClient::from_config(&config(addr)).expect("configured");
        let vectors = client.embed(&inputs()).await.unwrap();
        assert_eq!(vectors, vec![vec![1.0, 0.0], vec![0.0, 1.0]]);
        assert_eq!(requests.load(Ordering::Relaxed), 1);
    }

    /// A server that omits `index` is read in array order.
    #[tokio::test]
    async fn a_missing_index_is_the_array_position() {
        let (addr, _) = serve(
            r#"{"data":[{"embedding":[1.0,0.0]},{"embedding":[0.0,1.0]}]}"#,
            false,
        );
        let client = EmbeddingClient::from_config(&config(addr)).expect("configured");
        assert_eq!(
            client.embed(&inputs()).await.unwrap(),
            vec![vec![1.0, 0.0], vec![0.0, 1.0]]
        );
    }

    #[tokio::test]
    async fn malformed_answers_are_errors_not_partial_batches() {
        for body in [
            r#"{"data":[]}"#,
            r#"{"data":[{"index":5,"embedding":[1.0,0.0]}]}"#,
            r#"{"data":[{"index":0,"embedding":[1.0,0.0]},{"index":0,"embedding":[1.0,0.0]}]}"#,
            r#"{"data":[{"index":0,"embedding":[1.0]},{"index":1,"embedding":[1.0,0.0]}]}"#,
            r#"{"data":[{"index":0,"embedding":[1.0,"x"]},{"index":1,"embedding":[1.0,0.0]}]}"#,
            r#"{"nope":[]}"#,
        ] {
            let (addr, _) = serve(body, false);
            let client = EmbeddingClient::from_config(&config(addr)).expect("configured");
            assert!(client.embed(&inputs()).await.is_err(), "accepted {body}");
        }
    }

    #[tokio::test]
    async fn a_non_2xx_is_an_error() {
        let (addr, _) = serve(r#"{"data":[]}"#, true);
        let mut cfg = config(addr);
        cfg.embed_api_key = None;
        let client = EmbeddingClient::from_config(&cfg).expect("configured");
        let error = client.embed(&inputs()).await.unwrap_err();
        assert!(error.contains("401"), "{error}");
    }

    #[test]
    fn no_endpoint_means_no_client() {
        assert!(EmbeddingClient::from_config(&Config::default()).is_none());
    }

    #[test]
    fn the_model_id_names_the_endpoint_too() {
        let (addr, _) = serve(r#"{"data":[]}"#, false);
        let client = EmbeddingClient::from_config(&config(addr)).expect("configured");
        let id = client.model_id();
        assert!(id.starts_with("test-model @ http://"), "{id}");
        assert!(id.contains(&addr.to_string()), "{id}");
    }

    #[test]
    fn debug_never_prints_the_key() {
        let (addr, _) = serve(r#"{"data":[]}"#, false);
        let client = EmbeddingClient::from_config(&config(addr)).expect("configured");
        let printed = format!("{client:?}");
        assert!(printed.contains("redacted"), "{printed}");
        assert!(!printed.contains("test-key"), "{printed}");
    }

    #[test]
    fn an_over_length_input_is_trimmed_on_a_character_boundary() {
        let long = "é".repeat(MAX_TEXT_CHARS);
        let trimmed = trim(&long);
        assert_eq!(trimmed.len(), MAX_TEXT_CHARS);
        assert!(trimmed.chars().all(|c| c == 'é'));
        assert_eq!(trim("short"), "short");
    }
}
