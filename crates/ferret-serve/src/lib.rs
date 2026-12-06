//! `ferret serve`: the same tools over HTTP.
//!
//! The reference's `serve` has three transports (REST, StreamableHTTP MCP, SSE) and an optional
//! Firecrawl shim. This build ships **REST only**, and says so: `/mcp` and `/sse` are 404s with a
//! documented reason, because `ferret mcp` is stdio and a route that answered a *different* protocol
//! under the same name would be worse than an honest 404.
//!
//! # What is shared with the MCP surface
//!
//! Everything inside a tool call. The handlers live in [`ferret_mcp::handlers`], so REST and MCP call
//! the same function with the same parameter type and differ only in the envelope:
//!
//! * a success is a `200` with the JSON body (MCP: a text content block),
//! * a tool-level failure is a 4xx/5xx with the body (MCP: an error-flagged block),
//! * an unparseable request is `400 invalid_input` with `stage: validate` (MCP: a protocol error).
//!
//! A second copy of those lines for REST is exactly how two surfaces come to disagree about what a
//! tool does.
//!
//! # The router is a function, the socket is a wrapper
//!
//! [`router::Router::handle`] takes a method, path, headers and body and returns a status, headers and
//! body. This module is the only code that knows about sockets. `docs/spec/serve-runtime.md` is the written
//! form of that split.

pub mod auth;
pub mod errors;
pub mod limits;
pub mod openapi;
pub mod router;

use std::convert::Infallible;
use std::sync::Arc;

use ferret_config::Config;
use ferret_mcp::WebferretServer;
use http_body_util::Full;
use hyper::body::Bytes;
use hyper_util::rt::TokioIo;

pub use auth::{AuthContext, BindGate, evaluate_bind_gate, is_loopback_bind, resolve_token};
pub use router::{NOT_SERVED, Request, Response, Router, TOOLS};

/// The response body type this layer produces.
type Body = Full<Bytes>;

/// Something that can answer `GET /health`.
///
/// A trait rather than a concrete probe because health is the one route whose *inputs* differ per
/// caller: the daemon has a start instant and a browser directory, and a test has neither.
pub trait Health: Send + Sync {
    fn report(&self) -> Result<ferret_ops::HealthReport, errors::HttpError>;
}

/// An injected health probe.
#[derive(Clone)]
pub struct HealthSource(Arc<dyn Health>);

impl HealthSource {
    pub fn new(probe: impl Health + 'static) -> Self {
        Self(Arc::new(probe))
    }

    /// The daemon's own probe for a running process.
    pub fn for_config(config: &Config) -> Self {
        Self::new(DaemonHealth {
            probe: ferret_ops::HealthProbe::now(config),
        })
    }

    pub fn report(&self) -> Result<ferret_ops::HealthReport, errors::HttpError> {
        self.0.report()
    }
}

/// The daemon's own probe. Holds the start instant so `uptime_seconds` is real.
pub struct DaemonHealth {
    /// Public so a test can pin the browser state and the start instant instead of asserting on
    /// whatever this machine happens to have installed.
    pub probe: ferret_ops::HealthProbe,
}

impl Health for DaemonHealth {
    fn report(&self) -> Result<ferret_ops::HealthReport, errors::HttpError> {
        Ok(ferret_ops::HealthReport::from_probe(&self.probe))
    }
}

/// Bind, accept, and answer until the returned handle is dropped.
///
/// Returns the base URL once the socket is listening, so a caller can print it — and a test can
/// connect — without guessing the port when `0` was requested.
pub async fn serve(
    bind_host: &str,
    port: u16,
    server: Arc<WebferretServer>,
    auth: AuthContext,
    health: HealthSource,
) -> std::io::Result<Serving> {
    let router = Arc::new(Router::new(server, auth, health));
    let listener = tokio::net::TcpListener::bind((bind_host, port)).await?;
    let local = listener.local_addr()?;
    // The port comes from the listener, not from the argument: with `0` the kernel chose it.
    let base = format!("http://{bind_host}:{}", local.port());

    let acceptor = tokio::spawn(async move {
        loop {
            let Ok((stream, _peer)) = listener.accept().await else {
                continue;
            };
            let router = Arc::clone(&router);
            tokio::spawn(async move {
                let service = hyper::service::service_fn(move |request| {
                    let router = Arc::clone(&router);
                    async move { Ok::<_, Infallible>(handle_http(router, request).await) }
                });
                if let Err(error) = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await
                {
                    tracing::debug!(%error, "connection ended");
                }
            });
        }
    });

    Ok(Serving { base, acceptor })
}

/// A running daemon. Dropping it stops accepting.
pub struct Serving {
    base: String,
    acceptor: tokio::task::JoinHandle<()>,
}

impl Serving {
    /// The URL the daemon answers on.
    pub fn base_url(&self) -> &str {
        &self.base
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.acceptor.abort();
    }
}

/// One HTTP request, translated into the router's vocabulary and back.
async fn handle_http(
    router: Arc<Router>,
    request: hyper::Request<hyper::body::Incoming>,
) -> hyper::Response<Body> {
    let (parts, body) = request.into_parts();
    // A header value that is not valid text becomes nothing rather than a guess, which is the safe
    // direction: a malformed `Authorization` reads as "no token" and the request is refused.
    let headers: Vec<(String, String)> = parts
        .headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                value.to_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    let path = parts
        .uri
        .path_and_query()
        .map(|path| path.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());

    let cap = limits::body_cap_for(path.strip_prefix("/v1/").unwrap_or(""));
    let body = match limits::read_capped(body, cap).await {
        Ok(bytes) => bytes,
        Err(limits::BodyError::TooLarge) => {
            return to_http(Response::from(errors::body_too_large(cap)));
        }
        Err(limits::BodyError::Read(message)) => {
            // From the caller's side the body never arrived, which is the same 400 an unparseable
            // request gets — a third failure shape would only be a puzzle.
            tracing::debug!(%message, "request body read failed");
            return to_http(Response::from(errors::invalid_json()));
        }
    };

    let response = router
        .handle(Request {
            method: parts.method.as_str().to_string(),
            path,
            headers,
            body,
        })
        .await;
    to_http(response)
}

fn to_http(response: Response) -> hyper::Response<Body> {
    let mut builder = hyper::Response::builder()
        .status(response.status)
        .header("content-type", response.content_type);
    for (name, value) in &response.headers {
        builder = builder.header(*name, value);
    }
    match builder.body(Body::new(Bytes::from(response.body))) {
        Ok(response) => response,
        Err(error) => {
            // A `200` with a body nothing can read is the worst answer available: it says the tool
            // ran and produced nothing. Say the response could not be built.
            tracing::error!(%error, status = response.status, "could not build the HTTP response");
            internal_error()
        }
    }
}

/// The last-resort response.
fn internal_error() -> hyper::Response<Body> {
    let mut response = hyper::Response::new(Body::new(Bytes::from_static(
        b"{\"ok\":false,\"error\":\"internal_error\"}",
    )));
    *response.status_mut() = hyper::StatusCode::INTERNAL_SERVER_ERROR;
    response
}

impl From<errors::HttpError> for Response {
    fn from(error: errors::HttpError) -> Self {
        Response {
            status: error.status,
            content_type: "application/json",
            headers: error.headers,
            body: serde_json::to_string(&error.body).unwrap_or_else(|_| "{}".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(ferret_ops::HealthReport);

    impl Health for Fixed {
        fn report(&self) -> Result<ferret_ops::HealthReport, errors::HttpError> {
            Ok(self.0.clone())
        }
    }

    fn report() -> ferret_ops::HealthReport {
        ferret_ops::HealthReport {
            status: "healthy",
            searxng: "not_configured",
            browsers: "not_installed",
            cache: "active",
            uptime_seconds: 7,
        }
    }

    #[test]
    fn a_health_source_can_be_replaced_for_a_test() {
        let source = HealthSource::new(Fixed(report()));
        let report = source.report().expect("a report");
        assert_eq!(report.browsers, "not_installed");
        assert_eq!(report.uptime_seconds, 7);
    }

    #[test]
    fn a_response_that_cannot_be_built_is_a_500() {
        // A header value with a newline in it is not a legal HTTP header, so building the response
        // fails — and the answer must say so rather than arriving as an empty 200.
        let response = Response {
            status: 200,
            content_type: "application/json",
            headers: vec![("x-echo", "a\nb".to_string())],
            body: "{}".to_string(),
        };
        let built = to_http(response);
        assert_eq!(built.status(), hyper::StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn a_good_response_keeps_its_status_and_headers() {
        let response = Response {
            status: 429,
            content_type: "application/json",
            headers: vec![("retry-after", "5".to_string())],
            body: "{\"ok\":false}".to_string(),
        };
        let built = to_http(response);
        assert_eq!(built.status(), 429);
        assert_eq!(built.headers()["retry-after"], "5");
        assert_eq!(built.headers()["content-type"], "application/json");
    }
}
