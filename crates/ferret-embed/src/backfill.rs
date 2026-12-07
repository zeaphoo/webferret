//! Filling the local vector table from the page cache.
//!
//! `ferret embed` walks the newest cached pages that have no current vector, embeds each one, and
//! writes the result. One page's failure does not stop the run: a service that rejects a single
//! over-length body should cost that page, not the whole backfill, and the report says how many
//! failed so the caller can retry.
//!
//! The model id stored with a vector is the client's **provenance** id — model plus endpoint — so
//! switching services never mixes two incomparable vector spaces under one name.

use ferret_store::Store;
use serde::Serialize;

use crate::EmbeddingClient;

/// What one backfill did.
#[derive(Debug, Clone, Serialize)]
pub struct BackfillReport {
    /// The provenance id the vectors were written under.
    pub model: String,
    pub dimensions: usize,
    /// Pages embedded and stored in this run.
    pub embedded: usize,
    /// Pages the service refused, or whose answer was malformed.
    pub failed: usize,
    /// Vectors this model has now, including ones written before this run.
    pub total_vectors: i64,
}

/// Embed up to `limit` cached pages that lack a current vector.
///
/// `force` re-embeds pages whose stored vector is still current. Without it, a page whose content
/// hash changed is already a candidate: its old vector describes text that is gone.
pub async fn backfill(
    store: &Store,
    client: &EmbeddingClient,
    limit: usize,
    force: bool,
) -> BackfillReport {
    let model = client.model_id();
    let dimensions = client.dimensions();
    let pages = match store.pages_for_embedding(&model, limit.max(1), force) {
        Ok(pages) => pages,
        Err(error) => {
            tracing::warn!(error = %error, "could not list pages to embed");
            Vec::new()
        }
    };

    let mut embedded = 0usize;
    let mut failed = 0usize;
    for page in &pages {
        let text = page.embed_text();
        match client.embed(std::slice::from_ref(&text)).await {
            Ok(mut vectors) if vectors.len() == 1 => {
                let vector = vectors.remove(0);
                match store.put_vector(&page.url, &model, dimensions, &page.content_hash, &vector) {
                    Ok(()) => embedded += 1,
                    Err(error) => {
                        tracing::warn!(url = %page.url, error = %error, "could not store a vector");
                        failed += 1;
                    }
                }
            }
            Ok(_) => {
                tracing::warn!(url = %page.url, "embedding returned the wrong number of vectors");
                failed += 1;
            }
            Err(error) => {
                tracing::warn!(url = %page.url, error = %error, "could not embed a page");
                failed += 1;
            }
        }
    }

    let total_vectors = store.vector_count(&model).unwrap_or(0);
    BackfillReport {
        model,
        dimensions,
        embedded,
        failed,
        total_vectors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_store::NewContent;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    fn serve(body: &'static str) -> (String, Arc<AtomicUsize>) {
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
                    let _ = stream.read(&mut buf);
                    counter.fetch_add(1, Ordering::Relaxed);
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                });
            }
        });
        (format!("http://{addr}"), requests)
    }

    fn store_with(pages: &[&str]) -> Store {
        let store = Store::in_memory().unwrap();
        for url in pages {
            store
                .put_content(&NewContent {
                    url: url.to_string(),
                    title: Some("t".to_string()),
                    markdown: Some("body".to_string()),
                    ..NewContent::default()
                })
                .unwrap();
        }
        store
    }

    #[tokio::test]
    async fn pages_are_embedded_and_counted() {
        let (base, requests) = serve(r#"{"data":[{"index":0,"embedding":[1.0,0.0]}]}"#);
        let cfg = ferret_config::Config {
            embed_api_base: Some(base),
            embed_model: "m".into(),
            embed_dimensions: 2,
            ..ferret_config::Config::default()
        };
        let client = EmbeddingClient::from_config(&cfg).expect("configured");
        let store = store_with(&["https://a.example/", "https://b.example/"]);

        let report = backfill(&store, &client, 10, false).await;
        assert_eq!(report.embedded, 2);
        assert_eq!(report.failed, 0);
        assert_eq!(report.total_vectors, 2);
        assert_eq!(requests.load(Ordering::Relaxed), 2);

        // A second run has nothing to do: both vectors are current.
        let again = backfill(&store, &client, 10, false).await;
        assert_eq!(again.embedded, 0);
        assert_eq!(again.total_vectors, 2);
    }

    #[tokio::test]
    async fn a_refused_page_is_counted_and_the_run_continues() {
        let (base, requests) = serve(r#"{"data":[]}"#);
        let cfg = ferret_config::Config {
            embed_api_base: Some(base),
            embed_model: "m".into(),
            embed_dimensions: 2,
            ..ferret_config::Config::default()
        };
        let client = EmbeddingClient::from_config(&cfg).expect("configured");
        let store = store_with(&["https://a.example/", "https://b.example/"]);

        let report = backfill(&store, &client, 10, false).await;
        assert_eq!(report.embedded, 0);
        assert_eq!(report.failed, 2);
        assert_eq!(report.total_vectors, 0);
        assert_eq!(requests.load(Ordering::Relaxed), 2, "each page was tried");
    }

    #[tokio::test]
    async fn the_limit_bounds_one_run() {
        let (base, _) = serve(r#"{"data":[{"index":0,"embedding":[1.0,0.0]}]}"#);
        let cfg = ferret_config::Config {
            embed_api_base: Some(base),
            embed_model: "m".into(),
            embed_dimensions: 2,
            ..ferret_config::Config::default()
        };
        let client = EmbeddingClient::from_config(&cfg).expect("configured");
        let store = store_with(&["https://a.example/", "https://b.example/"]);

        let report = backfill(&store, &client, 1, false).await;
        assert_eq!(report.embedded, 1);
        assert_eq!(report.total_vectors, 1);
    }
}
