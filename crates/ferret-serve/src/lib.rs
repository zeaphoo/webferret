//! `ferret serve`: the same ten tools over HTTP.
//!
//! The reference's `serve` has three transports (REST, StreamableHTTP MCP, SSE) and an optional
//! Firecrawl shim. This build ships **REST only**, and says so: `/mcp` and `/sse` are 404s with a
//! documented reason, because `ferret mcp` is stdio and a route that answered a *different* protocol
//! under the same name would be worse than an honest 404.
//!
//! # What is shared with the MCP surface
//!
//! Everything inside a tool call. The handlers moved out of the `#[tool]` methods into
//! [`ferret_mcp::handlers`], so REST and MCP call the same function with the same parameter type and
//! differ only in the envelope:
//!
//! * a success is a 200 with the JSON body (MCP: a text content block),
//! * a tool-level failure is a 4xx/5xx with the body (MCP: an error-flagged block),
//! * an unparseable request is `400 invalid_input` with `stage: validate` (MCP: a protocol error).
//!
//! A second copy of those 500 lines for REST is exactly how the two surfaces come to disagree about
//! what a tool does.
//!
//! # The router is a function, the socket is a wrapper
//!
//! [`router::Router::handle`] takes a method, path, headers and body and returns a status, headers and
//! body. [`serve`] is the only code that knows about sockets. That is what lets the parity suite
//! replay the reference's captured requests offline instead of on a bound port.

pub mod auth;
pub mod errors;
pub mod limits;
pub mod openapi;
pub mod router;

use std::sync::Arc;

use ferret_config::Config;
use ferret_mcp::WebferretServer;
use hyper::body::Bytes;
use hyper_util::rt::TokioIo;

pub use auth::{AuthContext, BindGate, evaluate_bind_gate, is_loopback_bind, resolve_token};
pub use router::{NOT_SERVED, Request, Response, Router, TOOLS};

/// Something that can answer `GET /health`.
///
/// A trait rather than a concrete probe because health is the one route whose *inputs* differ per
/// caller: the daemon has a start instant and a browser manager, and a test has neither.
pub trait HealthProbe: Send + Sync {
    fn report(&self) -> Result<ferret_ops::HealthReport, errors::HttpError>;
}

/// The daemon's own health: started now, browser presence read from disk.
#[derive(Clone)]
pub struct HealthSource(Arc<dyn HealthProbe>);

impl HealthSource {
    pub fn new(probe: impl HealthProbe + 'static) -> Self {
        Self(Arc::new(probe))
    }

    /// The daemon's probe for a running process.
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

impl HealthProbe for DaemonHealth {
    fn report(&self) -> Result<ferret_ops::HealthReport, errors::HttpError> {
        Ok(ferret_ops::HealthReport::from_probe(&self.probe))
    }
}

/// Serve until the returned future is dropped or the process ends.
///
/// Returns the base URL once the socket is listening, so a caller can print it — and a test can
/// connect — without guessing the port when `port` was 0.
pub async fn serve(
    config: &Config,
    bind_host: &str,
    port: u16,
    server: Arc<WebferretServer>,
    auth: AuthContext,
    health: HealthSource,
) -> std::io::Result<Serving> {
    let router = Arc::new(Router::new(server, auth, health));
    let listener = tokio::net::TcpListener::bind((bind_host, port)).await?;
    let local = listener.local_addr()?;
    let base = format!("http://{bind_host}:{}", local.port());
    let _ = config;

    let acceptor = tokio::spawn(async move {
        loop {
            let Ok((stream, _peer)) = listener.accept().await else {
                continue;
            };
            let router = Arc::clone(&router);
            tokio::spawn(async move {
                let io = TokioIo::new(stream);
                let service = hyper::service::service_fn(
                    move |req: hyper::Request<hyper::body::Incoming>| {
                        let router = Arc::clone(&router);
                        async move { Ok::<_, std::convert::Infallible>(handle_http(router, req).await) }
                    },
                );
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(io, service)
                    .await;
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
    req: hyper::Request<hyper::body::Incoming>,
) -> hyper::Response<http_body_util::Full<Bytes>> {
    let (parts, body) = req.into_parts();
    let headers: Vec<(String, String)> = parts
        .headers
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_string(),
                v.to_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    let path = parts
        .uri
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());

    let cap = limits::body_cap_for(path.strip_prefix("/v1/").unwrap_or(""));
    let body = match limits::read_capped(body, cap).await {
        Ok(bytes) => bytes,
        Err(limits::BodyError::TooLarge) => {
            let error = errors::body_too_large(cap);
            return to_http(Response::from(error));
        }
        Err(limits::BodyError::Read(message)) => {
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

fn to_http(response: Response) -> hyper::Response<http_body_util::Full<Bytes>> {
    let mut builder = hyper::Response::builder()
        .status(response.status)
        .header("content-type", response.content_type);
    for (name, value) in &response.headers {
        builder = builder.header(*name, value);
    }
    builder
        .body(http_body_util::Full::new(Bytes::from(response.body)))
        .unwrap_or_else(|_| {
            hyper::Response::new(http_body_util::Full::new(Bytes::from_static(
                b"{\"error\":\"internal_error\"}",
            )))
        })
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

    impl HealthProbe for Fixed {
        fn report(&self) -> Result<ferret_ops::HealthReport, errors::HttpError> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn a_health_source_can_be_replaced_for_a_test() {
        let source = HealthSource::new(Fixed(ferret_ops::HealthReport {
            status: "healthy",
            searxng: "not_configured",
            browsers: "not_installed",
            cache: "active",
            uptime_seconds: 7,
        }));
        let report = source.report().expect("a report");
        assert_eq!(report.browsers, "not_installed");
        assert_eq!(report.uptime_seconds, 7);
    }
}
