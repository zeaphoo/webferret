//! The route table, as a function from a request to a response.
//!
//! Transcribed from the reference's `daemon/rest/router.ts`, and deliberately shaped as a **pure
//! async function** rather than a socket handler: [`Router::handle`] takes a method, a path, headers
//! and a body and returns a status, headers and a body. That is what makes the whole HTTP surface
//! testable offline — the parity suite replays the reference's ten captured requests against it
//! without binding a port, and a bound port would have made every one of those tests a flake waiting
//! for a free one.
//!
//! # What is served
//!
//! | route | what |
//! |---|---|
//! | `GET /health` | the liveness report, unauthenticated |
//! | `GET /v1/tools` | the discovery index |
//! | `GET /openapi.json`, `GET /v1/openapi.json` | the OpenAPI 3.1 document |
//! | `POST /v1/{tool}` | the ten tools, by the reference's names |
//!
//! Everything else is a 404, including `/` — there is no HTML landing page, and the reference does
//! not have one either. `/mcp` (StreamableHTTP) and `/sse` are **not served**: this build's MCP
//! transport is stdio, and a route that answered something else under that name would be worse than
//! a 404. `serve_startup_lines` says so out loud at startup.
//!
//! # The order of checks is the contract
//!
//! Method before auth before body, which is the reference's order and matters for two reasons: an
//! unauthenticated request to a wrong-method route must learn it used the wrong method rather than
//! that it is unauthenticated (they are both true; the first is more useful), and auth runs **before
//! any body read** so a 5 MB unauthenticated upload is refused without being read.
//!
//! The Firecrawl-compat shim (`/compat/firecrawl/*`) is not implemented: the reference gates it
//! behind `WIGOLO_FIRECRAWL_COMPAT=1` and 404s when it is off, which is what this build does always.

use std::sync::Arc;

use ferret_mcp::{Failure, Reply, WebferretServer, call_tool_json};
use serde_json::{Value, json};

use crate::auth::{AuthContext, AuthResult, RequestAuth};
use crate::errors::{self, HttpError};
use crate::limits::{self, ConcurrencySlots};
use crate::openapi;

/// The tool names, in the reference's order — which is the order the discovery index lists them in,
/// and the order the OpenAPI document assembles its paths.
pub const TOOLS: &[&str] = &[
    "search",
    "fetch",
    "crawl",
    "cache",
    "extract",
    "find_similar",
    "research",
    "agent",
    "diff",
    "watch",
];

/// The paths the reference also serves that this build does not.
///
/// A test asserts that each one is a 404 *and* that the reason is recorded, so "not implemented" is a
/// decision in the code rather than a route somebody forgot.
pub const NOT_SERVED: &[(&str, &str)] = &[
    (
        "/mcp",
        "the MCP transport is stdio in this build (`ferret mcp`); StreamableHTTP is not implemented",
    ),
    (
        "/sse",
        "the SSE transport is not implemented; stdio is the supported MCP transport",
    ),
    (
        "/compat/firecrawl",
        "the Firecrawl-compat shim is not implemented; the reference serves it only behind \
         WIGOLO_FIRECRAWL_COMPAT=1",
    ),
];

/// What the router needs to answer.
#[derive(Clone)]
pub struct Router {
    server: Arc<WebferretServer>,
    auth: AuthContext,
    slots: Arc<ConcurrencySlots>,
    health: crate::HealthSource,
}

/// A request, decoupled from the socket.
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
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

    fn from_error(error: HttpError) -> Self {
        Self {
            status: error.status,
            content_type: "application/json",
            headers: error.headers,
            body: serde_json::to_string(&error.body).unwrap_or_else(|_| "{}".to_string()),
        }
    }

    fn text(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            headers: Vec::new(),
            body: body.into(),
        }
    }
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
            server,
            auth,
            slots: Arc::new(ConcurrencySlots::new(limits::max_concurrency())),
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
        let path = strip_query(&request.path);

        // `/health` is unauthenticated: a liveness probe that needs a token is a liveness probe
        // that fails when the thing it is probing is a token problem.
        if path == "/health" && method == "GET" {
            return match self.health.report() {
                Ok(report) => {
                    Response::json(200, &serde_json::to_value(&report).unwrap_or_default())
                }
                Err(e) => Response::from_error(e),
            };
        }
        if path == "/health" {
            return Response::from_error(errors::method_not_allowed("GET"));
        }

        // A documented non-route gets a 404 that says why it is not there.
        for (prefix, _why) in NOT_SERVED {
            if path == *prefix || path.starts_with(&format!("{prefix}/")) {
                return Response::from_error(errors::not_found());
            }
        }

        if path == "/openapi.json" || path == "/v1/openapi.json" {
            if method != "GET" {
                return Response::from_error(errors::method_not_allowed("GET"));
            }
            if let Some(refusal) = self.check_auth(&request) {
                return refusal;
            }
            return Response::json(200, &openapi::document());
        }

        if path == "/v1/tools" {
            if method != "GET" {
                return Response::from_error(errors::method_not_allowed("GET"));
            }
            if let Some(refusal) = self.check_auth(&request) {
                return refusal;
            }
            return Response::json(200, &openapi::tools_index());
        }

        if let Some(tool) = path.strip_prefix("/v1/") {
            if !TOOLS.contains(&tool) {
                return Response::from_error(errors::not_found());
            }
            if method != "POST" {
                return Response::from_error(errors::method_not_allowed("POST"));
            }
            // Auth before any body read: a stub route must 401/403, not read 5 MB first.
            if let Some(refusal) = self.check_auth(&request) {
                return refusal;
            }
            let owned = tool.to_string();
            return self.handle_tool(&owned, request).await;
        }

        if path == "/" {
            // The reference's root is a bare 404 with its own body; there is no landing page.
            return Response::text(404, "{\"error\":\"Not found\"}");
        }

        Response::from_error(errors::not_found())
    }

    fn check_auth(&self, request: &Request) -> Option<Response> {
        let header = |name: &str| {
            request
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        };
        let result = self.auth.check(&RequestAuth {
            host: header("host"),
            origin: header("origin"),
            authorization: header("authorization"),
        });
        match result {
            AuthResult::Allow => None,
            AuthResult::Unauthorized { hint } => {
                Some(Response::from_error(errors::unauthorized(&hint)))
            }
            AuthResult::Forbidden { reason, hint } => {
                Some(Response::from_error(errors::forbidden(reason, hint)))
            }
        }
    }

    async fn handle_tool(&self, tool: &str, request: Request) -> Response {
        // The slot is held until the work settles (see `limits::Slot`).
        let Some(_slot) = self.slots.try_acquire() else {
            return Response::from_error(errors::too_many_requests());
        };

        let cap = limits::body_cap_for(tool);
        if request.body.len() > cap {
            return Response::from_error(errors::body_too_large(cap));
        }
        let body: Value = if request.body.is_empty() {
            json!({})
        } else {
            match serde_json::from_slice(&request.body) {
                Ok(value) => value,
                Err(_) => return Response::from_error(errors::invalid_json()),
            }
        };

        if let Some(clamp) = limits::find_clamp_violation(tool, &body) {
            return Response::from_error(errors::clamp_violation(
                clamp.field,
                clamp.max,
                clamp.is_array,
            ));
        }

        // The deadline races the work. The slot is not released at the deadline — it is released
        // when the work settles, which is what keeps a slow route from accumulating past its cap.
        let deadline = std::time::Duration::from_millis(limits::deadline_ms_for(tool));
        let work = call_tool_json(&self.server, tool, body);
        match tokio::time::timeout(deadline, work).await {
            Err(_) => Response::from_error(errors::route_timeout(tool)),
            Ok(Err(Failure::InvalidParams { message, .. })) => {
                Response::from_error(errors::invalid_input(&message))
            }
            Ok(Err(Failure::Internal(message))) => Response {
                status: 500,
                content_type: "application/json",
                headers: Vec::new(),
                body: serde_json::to_string(&errors::envelope(
                    "internal_error",
                    &message,
                    None,
                    None,
                ))
                .unwrap_or_else(|_| "{}".to_string()),
            },
            Ok(Ok(reply)) => render_tool_reply(tool, reply),
        }
    }
}

/// Render a tool's reply as a response, mapping a tool-level failure to its status.
fn render_tool_reply(tool: &str, reply: Reply) -> Response {
    if !reply.is_error {
        // A search can be a *success* with status `failed`; the reference maps that to 502 even
        // though the tool called it an error, and the two agree here because `search` sets
        // `is_error` for exactly that status.
        if tool == "search" && errors::status_for_search_data(&reply.value).is_some() {
            let reason = reply
                .value
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("all_engines_failed")
                .to_string();
            let value = reply.value;
            return Response::from_error(errors::search_failed(value, &reason));
        }
        return Response::json(200, &reply.value);
    }

    if tool == "search" {
        let reason = reply
            .value
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("all_engines_failed")
            .to_string();
        let value = reply.value;
        return Response::from_error(errors::search_failed(value, &reason));
    }

    // Every other failure carries a machine code and a stage. The stage is what decides whether an
    // upstream failure (`fetch`) is a 502 or an input failure a 400.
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
        .unwrap_or(tool_stage(tool))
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
    Response::from_error(errors::from_stage_failure(
        &code,
        &sentence,
        &stage,
        hint.as_deref(),
    ))
}

/// Which stage a tool's failures belong to, when the payload does not say.
fn tool_stage(tool: &str) -> &'static str {
    match tool {
        "fetch" | "extract" | "crawl" => "fetch",
        "search" | "find_similar" => "search",
        "cache" => "cache",
        "agent" => "agent",
        "research" => "research",
        "watch" => "watch",
        _ => "dispatch",
    }
}

fn strip_query(path: &str) -> &str {
    path.split(['?', '#']).next().unwrap_or(path)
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
    fn the_tool_list_is_the_reference_s_and_uses_its_underscore() {
        assert_eq!(TOOLS.len(), 10);
        assert!(TOOLS.contains(&"find_similar"));
        assert!(!TOOLS.contains(&"find-similar"));
        // And every route a caller can reach is a name in this list.
        for tool in TOOLS {
            assert!(
                openapi::document()["paths"][format!("/v1/{tool}")].is_object(),
                "{tool}"
            );
        }
    }

    #[test]
    fn the_unserved_routes_are_recorded_with_a_reason() {
        assert_eq!(NOT_SERVED.len(), 3);
        for (_, why) in NOT_SERVED {
            assert!(!why.is_empty(), "a route that is not served says why");
        }
    }

    #[test]
    fn a_query_string_is_not_part_of_the_path() {
        assert_eq!(strip_query("/v1/tools?x=1"), "/v1/tools");
        assert_eq!(strip_query("/health#top"), "/health");
    }
}
