//! The plain HTTP rung: one client, byte-capped reads, honest truncation.
//!
//! Deliberately narrow. It knows how to make one GET and how to stop reading at a
//! cap; it knows nothing about challenges, tiers or extraction. That separation is
//! what lets the fetch ladder decide *when* to escalate without the transport
//! having an opinion.
//!
//! # Why the cap is enforced while streaming
//!
//! Reading a body to completion and then measuring it defeats the purpose: a
//! 4 GB response would be fully resident before the cap was consulted. The cap is
//! applied per chunk, so memory stays bounded by the cap rather than by the
//! remote's willingness to send.

use std::path::Path;
use std::time::Duration;

use bytes::Bytes;
use ferret_config::Config;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};

/// Cap on redirects. A redirect chain that never terminates must not become a
/// hang with a plausible-looking cause.
const MAX_REDIRECTS: usize = 10;

/// Result of a streamed download.
#[derive(Debug, Clone)]
pub struct Downloaded {
    pub bytes: u64,
    /// SHA-256 of what landed on disk, hex. Computed while streaming so the
    /// verified hash and the written bytes cannot diverge.
    pub sha256: String,
}

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("request to {url} failed: {source}")]
    Request {
        url: String,
        #[source]
        source: reqwest::Error,
    },
    #[error("request to {url} timed out after {timeout_ms}ms")]
    Timeout { url: String, timeout_ms: u64 },
    #[error("{message}")]
    Error { message: String },
    #[error("invalid URL {url}: {reason}")]
    InvalidUrl { url: String, reason: String },
    #[error("response body could not be read: {source}")]
    Body {
        #[source]
        source: reqwest::Error,
    },
    #[error("download from {url} exceeded {limit} bytes")]
    TooLarge { url: String, limit: u64 },
    #[error("download from {url} could not be written to {path}: {source}")]
    Write {
        url: String,
        path: String,
        #[source]
        source: std::io::Error,
    },
}

impl HttpError {}

/// One response, already read to the cap.
#[derive(Debug, Clone)]
pub struct HttpResponse {
    /// The URL actually served, after redirects.
    pub final_url: String,
    pub status: u16,
    /// Header pairs, lowercased names.
    pub headers: Vec<(String, String)>,
    /// `Content-Type` without parameters, lowercased.
    pub content_type: Option<String>,
    pub body: Bytes,
    /// True when reading stopped at the cap, so `body` is a prefix.
    pub truncated: bool,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        let needle = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| *k == needle)
            .map(|(_, v)| v.as_str())
    }

    /// The body as UTF-8, replacing invalid sequences.
    ///
    /// Lossy on purpose: a page with a broken byte should still be readable, and
    /// the caller can see from the content type whether the body was ever text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// A client bound to one configuration.
#[derive(Debug, Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
    max_bytes: usize,
    timeout: Duration,
    user_agent: String,
}

impl HttpClient {
    pub fn new(cfg: &Config) -> Result<Self, HttpError> {
        let mut builder = reqwest::Client::builder()
            .user_agent(cfg.user_agent.clone())
            .timeout(Duration::from_millis(cfg.http_timeout_ms))
            .redirect(reqwest::redirect::Policy::limited(MAX_REDIRECTS))
            // Compression is negotiated by the transport; the cap then applies to
            // the decoded body, which is what the caller will actually parse.
            .gzip(true)
            .brotli(true)
            .deflate(true);
        if let Some(url) = cfg.effective_proxy() {
            // A proxy the caller configured is used for both schemes; loopback never leaves the
            // machine through it, because a local test server behind a remote proxy is a mystery
            // nobody needs.
            let mut proxy = reqwest::Proxy::all(url).map_err(|error| HttpError::Error {
                message: format!("invalid proxy_url: {error}"),
            })?;
            if let Some(no_proxy) = reqwest::NoProxy::from_string(&cfg.no_proxy_string()) {
                proxy = proxy.no_proxy(Some(no_proxy));
            }
            builder = builder.proxy(proxy);
        }
        let inner = builder.build().map_err(|source| HttpError::Request {
            url: "<client build>".to_string(),
            source,
        })?;
        Ok(Self {
            inner,
            max_bytes: cfg.max_response_bytes,
            timeout: Duration::from_millis(cfg.http_timeout_ms),
            user_agent: cfg.user_agent.clone(),
        })
    }

    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    pub fn user_agent(&self) -> &str {
        &self.user_agent
    }

    /// One GET, read to the cap.
    pub async fn get(
        &self,
        url: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<HttpResponse, HttpError> {
        self.get_with_cap(url, extra_headers, self.max_bytes).await
    }

    /// One GET with a caller-supplied byte cap.
    ///
    /// Assets use this so their 25 MiB policy does not inherit the page cap. A response whose
    /// `Content-Length` is already over the cap is refused before reading; a chunked body is read to
    /// the cap and reported as truncated, which the asset caller turns into a skip.
    pub async fn get_with_cap(
        &self,
        url: &str,
        extra_headers: &[(&str, &str)],
        cap: usize,
    ) -> Result<HttpResponse, HttpError> {
        let request = self.inner.get(self.parse(url)?);
        self.send_with_cap(request, url, extra_headers, cap).await
    }

    /// One `application/x-www-form-urlencoded` POST, read to the cap.
    ///
    /// Needed because DuckDuckGo's no-script endpoint answers a plain GET with a
    /// challenge and a form POST with results. Encoding is the caller's job: the
    /// body is passed through verbatim so an adapter controls its own escaping.
    pub async fn post_form(
        &self,
        url: &str,
        body: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<HttpResponse, HttpError> {
        let request = self
            .inner
            .post(self.parse(url)?)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body.to_string());
        self.send_with_cap(request, url, extra_headers, self.max_bytes)
            .await
    }

    /// One JSON POST, read to the cap.
    ///
    /// For an opt-in service the caller configured (a reranker or embedding endpoint). The
    /// response is returned whole rather than parsed here: what a JSON body means is the caller's
    /// contract, and this crate has no opinion about it.
    pub async fn post_json(
        &self,
        url: &str,
        body: &serde_json::Value,
        extra_headers: &[(&str, &str)],
    ) -> Result<HttpResponse, HttpError> {
        let request = self
            .inner
            .post(self.parse(url)?)
            .header("Content-Type", "application/json")
            .json(body);
        self.send_with_cap(request, url, extra_headers, self.max_bytes)
            .await
    }

    /// Stream a response straight to `dest`, hashing as it writes.
    ///
    /// Separate from [`Self::get`] because the two have different limits: a page
    /// body is capped by `max_response_bytes` (megabytes), while a browser archive
    /// is hundreds of megabytes. Reusing the page cap here would make every
    /// browser install fail.
    ///
    /// The file is written to `dest` directly; a caller that needs atomicity should
    /// pass a temporary path and rename after verifying `sha256`.
    pub async fn download_to_file(
        &self,
        url: &str,
        dest: &Path,
        limit: u64,
    ) -> Result<Downloaded, HttpError> {
        use std::io::Write as _;

        let request = self.inner.get(self.parse(url)?);
        let response =
            match tokio::time::timeout(self.timeout.max(Duration::from_secs(600)), request.send())
                .await
            {
                Err(_) => {
                    return Err(HttpError::Timeout {
                        url: url.to_string(),
                        timeout_ms: self.timeout.as_millis() as u64,
                    });
                }
                Ok(Err(source)) => {
                    return Err(HttpError::Request {
                        url: url.to_string(),
                        source,
                    });
                }
                Ok(Ok(r)) => r,
            };

        if !response.status().is_success() {
            return Err(HttpError::Error {
                message: format!("download returned HTTP {}", response.status()),
            });
        }
        if response.content_length().is_some_and(|len| len > limit) {
            return Err(HttpError::TooLarge {
                url: url.to_string(),
                limit,
            });
        }

        let mut file = std::fs::File::create(dest).map_err(|source| HttpError::Write {
            url: url.to_string(),
            path: dest.display().to_string(),
            source,
        })?;
        let mut hasher = Sha256::new();
        let mut written = 0u64;
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|source| HttpError::Body { source })?;
            written += chunk.len() as u64;
            if written > limit {
                return Err(HttpError::TooLarge {
                    url: url.to_string(),
                    limit,
                });
            }
            hasher.update(&chunk);
            file.write_all(&chunk).map_err(|source| HttpError::Write {
                url: url.to_string(),
                path: dest.display().to_string(),
                source,
            })?;
        }
        file.flush().map_err(|source| HttpError::Write {
            url: url.to_string(),
            path: dest.display().to_string(),
            source,
        })?;

        Ok(Downloaded {
            bytes: written,
            sha256: format!("{:x}", hasher.finalize()),
        })
    }

    fn parse(&self, url: &str) -> Result<reqwest::Url, HttpError> {
        let parsed = reqwest::Url::parse(url).map_err(|e| HttpError::InvalidUrl {
            url: url.to_string(),
            reason: e.to_string(),
        })?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(HttpError::InvalidUrl {
                url: url.to_string(),
                reason: format!("scheme `{}` is not http(s)", parsed.scheme()),
            });
        }
        Ok(parsed)
    }

    async fn send_with_cap(
        &self,
        mut request: reqwest::RequestBuilder,
        url: &str,
        extra_headers: &[(&str, &str)],
        cap: usize,
    ) -> Result<HttpResponse, HttpError> {
        for (name, value) in extra_headers {
            request = request.header(*name, *value);
        }

        // The client already carries a timeout, but an explicit one here gives a
        // distinguishable error and bounds the whole read, not just the response
        // head.
        let send = tokio::time::timeout(self.timeout, request.send());
        let response = match send.await {
            Err(_) => {
                return Err(HttpError::Timeout {
                    url: url.to_string(),
                    timeout_ms: self.timeout.as_millis() as u64,
                });
            }
            Ok(Err(source)) => {
                return Err(HttpError::Request {
                    url: url.to_string(),
                    source,
                });
            }
            Ok(Ok(r)) => r,
        };

        let final_url = response.url().to_string();
        let status = response.status().as_u16();
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_ascii_lowercase(),
                    v.to_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        let content_type = headers
            .iter()
            .find(|(k, _)| k == "content-type")
            .map(|(_, v)| v.split(';').next().unwrap_or(v).trim().to_ascii_lowercase());

        if response
            .content_length()
            .is_some_and(|length| length > cap as u64)
        {
            return Err(HttpError::TooLarge {
                url: url.to_string(),
                limit: cap as u64,
            });
        }

        let (body, truncated) = read_capped(response.bytes_stream(), cap)
            .await
            .map_err(|source| HttpError::Body { source })?;

        Ok(HttpResponse {
            final_url,
            status,
            headers,
            content_type,
            body,
            truncated,
        })
    }
}

/// Accumulate a byte stream until it ends or the cap is reached.
///
/// Returns `(bytes, truncated)`. `truncated` is true only when bytes were actually
/// dropped, so a body of exactly the cap size is not reported as truncated.
pub async fn read_capped<S, E>(mut stream: S, cap: usize) -> Result<(Bytes, bool), E>
where
    S: futures_util::Stream<Item = Result<Bytes, E>> + Unpin,
{
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        let remaining = cap.saturating_sub(buf.len());
        if chunk.len() <= remaining {
            buf.extend_from_slice(&chunk);
            continue;
        }
        // One chunk is pulled past the cap on purpose: without peeking there is
        // no way to tell "the body is exactly the cap" from "the body is larger",
        // and reporting a body of exactly the cap as truncated would be a lie.
        // One peek chunk is the price of an honest flag; the rest of the stream is
        // abandoned.
        buf.extend_from_slice(&chunk[..remaining]);
        return Ok((Bytes::from(buf), true));
    }
    Ok((Bytes::from(buf), false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;
    use std::io::ErrorKind;

    fn chunks(
        parts: &[&'static [u8]],
    ) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Unpin {
        stream::iter(
            parts
                .iter()
                .map(|p| Ok(Bytes::from_static(p)))
                .collect::<Vec<_>>(),
        )
    }

    #[tokio::test]
    async fn a_body_under_the_cap_is_read_whole() {
        let (body, truncated) = read_capped(chunks(&[b"hello ", b"world"]), 64)
            .await
            .unwrap();
        assert_eq!(&body[..], b"hello world");
        assert!(!truncated);
    }

    #[tokio::test]
    async fn a_body_exactly_at_the_cap_is_not_truncated() {
        let (body, truncated) = read_capped(chunks(&[b"12345", b"67890"]), 10)
            .await
            .unwrap();
        assert_eq!(&body[..], b"1234567890");
        assert!(!truncated, "a body of exactly the cap lost nothing");
    }

    #[tokio::test]
    async fn a_body_over_the_cap_stops_at_the_cap() {
        let (body, truncated) = read_capped(chunks(&[b"12345", b"67890", b"MORE"]), 10)
            .await
            .unwrap();
        assert_eq!(&body[..], b"1234567890");
        assert!(truncated, "the caller must be told bytes were dropped");
    }

    #[tokio::test]
    async fn the_cap_stops_the_read_instead_of_draining_the_stream() {
        // A long stream must not be consumed just to learn that it is long. The
        // cap is 8 bytes over 4-byte chunks, so at most three pulls are needed:
        // two to fill the buffer and one to discover there is more.
        let pulled = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = pulled.clone();
        let s = stream::iter((0..100).map(|_| b"aaaa".to_vec())).map(move |v| {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok::<_, std::io::Error>(Bytes::from(v))
        });
        futures_util::pin_mut!(s);

        let (body, truncated) = read_capped(s, 8).await.unwrap();

        assert_eq!(&body[..], b"aaaaaaaa");
        assert!(truncated);
        assert!(
            pulled.load(std::sync::atomic::Ordering::SeqCst) <= 3,
            "a 400-byte stream should stop after the cap plus one peek, not drain"
        );
    }

    #[tokio::test]
    async fn a_stream_error_propagates() {
        let s = stream::iter(vec![
            Ok(Bytes::from_static(b"ok")),
            Err(std::io::Error::new(ErrorKind::ConnectionReset, "reset")),
        ]);
        let err = read_capped(s, 64).await.unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ConnectionReset);
    }

    #[test]
    fn a_non_http_scheme_is_rejected_before_any_request() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = HttpClient::new(&Config::default()).unwrap();
        let err = rt
            .block_on(client.get("file:///etc/passwd", &[]))
            .unwrap_err();
        assert!(matches!(err, HttpError::InvalidUrl { .. }), "{err:?}");
    }
}
