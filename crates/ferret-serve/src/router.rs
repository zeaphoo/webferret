//! The route table, as a function from a request to a response.
//!
//! Behaviour is specified in `docs/spec/serve-routing.md`. The shape is deliberate: [`Router::handle`]
//! takes a method, a path, headers and a body and returns a status, headers and a body, so the whole
//! HTTP surface is testable **without binding a port** — the ten captured requests are replayed
//! offline by `tests/serve_snapshot.rs`.
//!
//! # Two decisions, in this order
//!
//! 1. [`Route::of`] answers *what is this request about* — a tool, a document, the health probe, a
//!    path this build does not serve, or nothing at all.
//! 2. Each route then decides whether the request may proceed: method first, then authentication,
//!    then the body.
//!
//! Keeping the two apart is why the per-route code below reads as one sentence each. The previous
//! shape interleaved them in a chain of `if path == …` blocks, which is also why every route had its
//! own copy of the method check.
//!
//! # The order of checks is contract, not convenience
//!
//! `GET /v1/diff` with no token is a **405 naming POST**, not a 401: both statements are true and the
//! method is the more useful one. Authentication runs **before any body is read**, so an
//! unauthenticated caller cannot spend the server's memory. And a path this build does not serve is
//! a 404 **before** auth, because "no such route" is what a caller needs to hear.
//!
//! # What this router does not serve
//!
//! `/mcp` never reaches this function: the daemon's connection loop delegates it to the MCP
//! StreamableHTTP service before the router is consulted (`crate::handle_mcp`). A direct call here
//! finds no route, which is honest for a REST router.
//!
//! `/sse` and `/compat/firecrawl` are 404s, and [`NOT_SERVED`] carries the reason each one is printed
//! at startup. The legacy SSE transport is not implemented; `/mcp` is the HTTP MCP transport.

use std::sync::Arc;

use ferret_mcp::{Failure, Reply, WebferretServer, call_tool_json};
use serde_json::{Value, json};

use crate::auth::{AuthContext, AuthResult, RequestAuth};
use crate::errors::{self, HttpError};
use crate::limits::{self, ConcurrencySlots};
use crate::openapi;

/// The tool names, in the order the discovery index lists them and the OpenAPI document assembles
/// their paths. One list, three readers.
pub const TOOLS: &[&str] = &[
    "search",
    "fetch",
    "crawl",
    "cache",
    "extract",
    "find_similar",
    "diff",
    "watch",
];

/// Paths this build does not serve, each with the sentence explaining why.
///
/// Asserted to be 404s by a test and printed at startup, so "not implemented" is a decision in the
/// code rather than a route somebody forgot.
pub const NOT_SERVED: &[(&str, &str)] = &[
    (
        "/sse",
        "the legacy SSE transport is not implemented; MCP over HTTP is served at /mcp          (StreamableHTTP)",
    ),
    (
        "/compat/firecrawl",
        "the Firecrawl-compat shim is reserved, not planned: it exists for other people's \
         integrations to migrate, not for agents (they use the CLI, MCP or REST). The scope is \
         recorded in openspec/config.yaml",
    ),
];

/// What a request is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Health,
    Tools,
    OpenApi,
    /// A tool this build serves, by its name in [`TOOLS`].
    ///
    /// `&'static str`, not a slice of the request's path: the name comes from the served roster, and
    /// borrowing it from the path would keep the request borrowed while its body is moved onward.
    Tool(&'static str),
    /// A path under `/v1/` that names no served tool.
    UnknownTool,
    /// A path this build deliberately does not serve.
    NotServed(&'static str),
    /// The bare root: a 404, because there is no HTML landing page.
    Root,
    /// Anything else.
    Nothing,
}

impl Route {
    /// Classify a path. The query string and fragment are not part of it.
    fn of(raw: &str) -> Self {
        let path = raw
            .split(['?', '#'])
            .next()
            .unwrap_or(raw)
            .trim_end_matches('/');
        let path = if path.is_empty() { "/" } else { path };

        if path == "/health" {
            return Self::Health;
        }
        for (prefix, _) in NOT_SERVED {
            if path == *prefix || path.starts_with(&format!("{prefix}/")) {
                return Self::NotServed(prefix);
            }
        }
        match path {
            "/v1/tools" => Self::Tools,
            "/openapi.json" | "/v1/openapi.json" => Self::OpenApi,
            "/" => Self::Root,
            _ => match path.strip_prefix("/v1/") {
                Some(tool) => match TOOLS.iter().find(|known| **known == tool) {
                    Some(known) => Self::Tool(known),
                    None => Self::UnknownTool,
                },
                None => Self::Nothing,
            },
        }
    }
}

/// A request, decoupled from the socket.
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// A response, decoupled from the socket.
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

impl Response {
    fn json(status: u16, value: &Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            headers: Vec::new(),
            body: serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string()),
        }
    }

    fn error(error: HttpError) -> Self {
        Self {
            status: error.status,
            content_type: "application/json",
            headers: error.headers,
            body: serde_json::to_string(&error.body).unwrap_or_else(|_| "{}".to_string()),
        }
    }
}

/// What the router needs to answer.
#[derive(Clone)]
pub struct Router {
    server: Arc<WebferretServer>,
    auth: AuthContext,
    slots: Arc<ConcurrencySlots>,
    health: crate::HealthSource,
}

impl std::fmt::Debug for Router {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Router")
            .field("bind_host", &self.auth.bind_host)
            .field("token", &self.auth.token.is_some())
            .field("slots", &self.slots.cap())
            .finish()
    }
}

impl Router {
    pub fn new(
        server: Arc<WebferretServer>,
        auth: AuthContext,
        health: crate::HealthSource,
    ) -> Self {
        Self {
            slots: Arc::new(ConcurrencySlots::new(limits::max_concurrency())),
            server,
            auth,
            health,
        }
    }

    /// The concurrency slots, for a caller that wants to log saturation.
    pub fn slots(&self) -> &ConcurrencySlots {
        &self.slots
    }

    /// Answer one request.
    pub async fn handle(&self, request: Request) -> Response {
        let method = request.method.to_ascii_uppercase();
        // Classified before the request is moved: the route borrows the path, and the tool arm
        // hands the body on.
        let route = Route::of(&request.path);

        match route {
            // Unauthenticated, and method-checked: a probe that accepts anything is a probe that
            // reports health for a POST it silently discarded.
            Route::Health => match require_method(&method, "GET") {
                Some(refusal) => refusal,
                None => match self.health.report() {
                    Ok(report) => {
                        Response::json(200, &serde_json::to_value(&report).unwrap_or_default())
                    }
                    Err(error) => Response::error(error),
                },
            },

            // Refused before auth: the route does not exist, which is the more useful statement.
            Route::NotServed(_) => Response::error(errors::not_found()),

            Route::OpenApi => self.document_route(&method, &request, "GET", openapi::document),
            Route::Tools => self.document_route(&method, &request, "GET", openapi::tools_index),

            Route::Tool(tool) => match require_method(&method, "POST") {
                Some(refusal) => refusal,
                None => match self.authorise(&request) {
                    Some(refusal) => refusal,
                    None => self.dispatch(tool, request).await,
                },
            },

            Route::UnknownTool => Response::error(errors::not_found()),

            // Its own body, and JSON like every other one: there is no landing page here.
            Route::Root => Response::json(404, &json!({ "error": "Not found" })),

            Route::Nothing => Response::error(errors::not_found()),
        }
    }

    /// A GET that returns a document: method, then auth, then the builder.
    fn document_route(
        &self,
        method: &str,
        request: &Request,
        allow: &str,
        build: impl FnOnce() -> Value,
    ) -> Response {
        if let Some(refusal) = require_method(method, allow) {
            return refusal;
        }
        if let Some(refusal) = self.authorise(request) {
            return refusal;
        }
        Response::json(200, &build())
    }

    /// The request gate. `None` means the request may proceed.
    fn authorise(&self, request: &Request) -> Option<Response> {
        let result = self.auth.check(&RequestAuth {
            host: request.header("host"),
            origin: request.header("origin"),
            authorization: request.header("authorization"),
        });
        match result {
            AuthResult::Allow => None,
            AuthResult::Unauthorized { hint } => Some(Response::error(errors::unauthorized(hint))),
            AuthResult::Forbidden { reason, hint } => {
                Some(Response::error(errors::forbidden(reason, hint)))
            }
        }
    }

    /// Run one tool under a slot and a deadline.
    async fn dispatch(&self, tool: &str, request: Request) -> Response {
        // The slot is held until the work settles; dropping it here would be a leak of capacity or,
        // worse, a cap that stops counting the work it is supposed to bound.
        let Some(_slot) = self.slots.try_acquire() else {
            return Response::error(errors::too_many_requests());
        };

        let cap = limits::body_cap_for(tool);
        if request.body.len() > cap {
            return Response::error(errors::body_too_large(cap));
        }
        let body: Value = if request.body.is_empty() {
            json!({})
        } else {
            match serde_json::from_slice(&request.body) {
                Ok(value) => value,
                Err(_) => return Response::error(errors::invalid_json()),
            }
        };
        if let Some(clamp) = limits::find_clamp_violation(tool, &body) {
            return Response::error(errors::clamp_violation(
                clamp.field,
                clamp.max,
                clamp.is_array,
            ));
        }

        let deadline = std::time::Duration::from_millis(limits::deadline_ms_for(tool));
        match tokio::time::timeout(deadline, call_tool_json(&self.server, tool, body)).await {
            Err(_) => Response::error(errors::route_timeout(tool)),
            Ok(Err(failure)) => failure_response(failure),
            Ok(Ok(reply)) => reply_response(tool, reply),
        }
    }
}

/// A wrong method, or `None` when it matches.
fn require_method(method: &str, allow: &str) -> Option<Response> {
    (method != allow).then(|| Response::error(errors::method_not_allowed(allow)))
}

/// A request that never became a tool call.
fn failure_response(failure: Failure) -> Response {
    match failure {
        Failure::InvalidParams { message, .. } => Response::error(errors::invalid_input(&message)),
        Failure::Internal(message) => Response::json(
            500,
            &errors::envelope("internal_error", &message, None, None),
        ),
    }
}

/// A tool's answer, as a status and a body.
///
/// Two things make this less trivial than it looks. `search` reports a failure **inside a successful
/// envelope** (`status: "failed"`), so it has one path that both its error and its success case
/// reach — and the body survives that path, because a caller debugging a failed search wants the
/// telemetry more than the sentence. Everything else splits cleanly on `is_error`.
fn reply_response(tool: &str, reply: Reply) -> Response {
    if tool == "search" {
        if let Some(status) = errors::status_for_search_data(&reply.value) {
            let reason = reply
                .value
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("all_engines_failed")
                .to_string();
            // `502` for `failed`; a body with no status but an `error` string is a `500`.
            let error = if status == 502 {
                errors::search_failed(reply.value, &reason)
            } else {
                errors::from_stage_failure("search_failed", &reason, "search", None)
            };
            return Response::error(error);
        }
        return Response::json(200, &reply.value);
    }

    if !reply.is_error {
        return Response::json(200, &reply.value);
    }

    // A tool-level failure carries a machine code and, usually, the stage it happened at. The stage
    // decides whether an upstream failure is a 502 or an input failure a 400.
    let code = reply
        .value
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("internal_error")
        .to_string();
    let stage = reply
        .value
        .get("stage")
        .and_then(Value::as_str)
        .unwrap_or_else(|| fallback_stage(tool))
        .to_string();
    let sentence = reply
        .value
        .get("error_reason")
        .and_then(Value::as_str)
        .or_else(|| reply.value.get("error").and_then(Value::as_str))
        .unwrap_or("the tool failed")
        .to_string();
    let hint = reply
        .value
        .get("hint")
        .and_then(Value::as_str)
        .map(str::to_string);
    Response::error(errors::from_stage_failure(
        &code,
        &sentence,
        &stage,
        hint.as_deref(),
    ))
}

/// Which stage a tool's failures belong to when the payload does not say.
///
/// A `[[tool, stage]]` table rather than a `match`, so it sits beside [`TOOLS`] and a missing entry
/// is visible rather than implied by a `_ =>` arm.
const FALLBACK_STAGES: &[(&str, &str)] = &[
    ("search", "search"),
    ("find_similar", "search"),
    ("fetch", "fetch"),
    ("extract", "fetch"),
    ("crawl", "fetch"),
    ("cache", "cache"),
    ("watch", "watch"),
    ("diff", "dispatch"),
];

fn fallback_stage(tool: &str) -> &'static str {
    FALLBACK_STAGES
        .iter()
        .find(|(name, _)| *name == tool)
        .map(|(_, stage)| *stage)
        .unwrap_or("dispatch")
}

/// The lines a daemon prints at startup: where it is, how it is protected, and what is not served.
///
/// Prose on stderr, like every other surface: stdout belongs to a protocol, not to a log.
pub fn serve_startup_lines(base: &str, auth: &AuthContext) -> Vec<String> {
    let auth_state = if auth.token.is_some() {
        "bearer token required (FERRET_API_TOKEN)"
    } else if !auth.bind_is_loopback && auth.allow_unauthenticated {
        "UNAUTHENTICATED (open remote access — operator override)"
    } else {
        "open on loopback only"
    };
    let mut lines = vec![
        format!("Daemon running at {base}"),
        format!("Health check: curl {base}/health"),
        format!("REST API: {base}/v1  (OpenAPI: {base}/openapi.json)"),
        format!("Auth: {auth_state}"),
        format!("MCP (StreamableHTTP): {base}/mcp  (stdio: `ferret mcp`)"),
    ];
    for (path, why) in NOT_SERVED {
        lines.push(format!("Not served: {path} — {why}"));
    }
    lines.push("MCP over stdio: `ferret mcp`".to_string());
    lines.push(String::new());
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_are_classified_without_a_socket() {
        assert_eq!(Route::of("/health"), Route::Health);
        assert_eq!(Route::of("/health?full=1"), Route::Health);
        assert_eq!(Route::of("/v1/tools"), Route::Tools);
        assert_eq!(Route::of("/openapi.json"), Route::OpenApi);
        assert_eq!(Route::of("/v1/openapi.json"), Route::OpenApi);
        assert_eq!(Route::of("/v1/diff"), Route::Tool("diff"));
        assert_eq!(Route::of("/v1/find_similar"), Route::Tool("find_similar"));
        assert_eq!(Route::of("/v1/nope"), Route::UnknownTool);
        assert_eq!(Route::of("/"), Route::Root);
        assert_eq!(Route::of(""), Route::Root);
        assert_eq!(Route::of("/nope"), Route::Nothing);
    }

    #[test]
    fn the_unserved_paths_are_recognised_with_their_subpaths() {
        // `/mcp` is delegated by the connection loop, never classified here: a REST router that
        // claimed it would answer the wrong protocol.
        assert_eq!(Route::of("/mcp"), Route::Nothing);
        assert_eq!(Route::of("/sse"), Route::NotServed("/sse"));
        assert_eq!(
            Route::of("/compat/firecrawl/v1/scrape"),
            Route::NotServed("/compat/firecrawl")
        );
        assert_eq!(
            Route::of("/compat/firecrawl"),
            Route::NotServed("/compat/firecrawl")
        );
    }

    #[test]
    fn a_trailing_slash_is_the_same_route() {
        assert_eq!(Route::of("/v1/tools/"), Route::Tools);
        assert_eq!(Route::of("/health/"), Route::Health);
    }

    #[test]
    fn every_served_tool_has_a_fallback_stage() {
        for tool in TOOLS {
            let stage = fallback_stage(tool);
            assert!(!stage.is_empty(), "{tool}");
            assert!(
                FALLBACK_STAGES.iter().any(|(name, _)| name == tool),
                "{tool} has no row in FALLBACK_STAGES"
            );
        }
        assert_eq!(fallback_stage("something-new"), "dispatch");
    }

    #[test]
    fn a_wrong_method_names_the_right_one() {
        let refusal = require_method("GET", "POST").expect("a refusal");
        assert_eq!(refusal.status, 405);
        assert_eq!(refusal.headers, vec![("Allow", "POST".to_string())]);
        assert!(require_method("POST", "POST").is_none());
    }

    #[test]
    fn the_unserved_list_has_a_reason_for_each_entry() {
        assert_eq!(NOT_SERVED.len(), 2);
        for (path, why) in NOT_SERVED {
            assert!(path.starts_with('/'), "{path}");
            assert!(!why.is_empty(), "{path} has no reason");
        }
    }
}
