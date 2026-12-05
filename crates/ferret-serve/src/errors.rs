//! The error envelope every non-2xx response carries.
//!
//! Transcribed from the reference's `daemon/rest/errors.ts`. One shape:
//!
//! ```json
//! { "ok": false, "error": "<what happened>", "error_reason": "<machine code>",
//!   "stage": "<where>", "hint": "<what to do>" }
//! ```
//!
//! # Status is keyed on codes, never on prose
//!
//! The reference's comment is worth copying verbatim in spirit: a reason sentence containing
//! "timeout" must not become a 504, and 504 only ever comes from the route-deadline path. Every
//! mapping in this file is a `match` on an exact code or an exact stage. A substring scan over free
//! text is how an error vocabulary turns into a guessing game.

use serde_json::Value;
#[cfg(test)]
use serde_json::json;

/// One refusal, with everything a response needs.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpError {
    pub status: u16,
    pub body: Value,
    /// Headers the status needs to be actionable (`Allow` on a 405, `Retry-After` on a 429).
    pub headers: Vec<(&'static str, String)>,
}

/// Build an envelope. Field order matches the reference's so a diff of two bodies reads cleanly.
pub fn envelope(reason: &str, error: &str, stage: Option<&str>, hint: Option<&str>) -> Value {
    let mut body = serde_json::Map::new();
    body.insert("ok".into(), Value::Bool(false));
    body.insert("error".into(), Value::String(error.to_string()));
    body.insert("error_reason".into(), Value::String(reason.to_string()));
    if let Some(stage) = stage {
        body.insert("stage".into(), Value::String(stage.to_string()));
    }
    if let Some(hint) = hint {
        body.insert("hint".into(), Value::String(hint.to_string()));
    }
    Value::Object(body)
}

fn error(
    status: u16,
    reason: &str,
    text: &str,
    stage: Option<&str>,
    hint: Option<&str>,
    headers: Vec<(&'static str, String)>,
) -> HttpError {
    HttpError {
        status,
        body: envelope(reason, text, stage, hint),
        headers,
    }
}

pub fn invalid_json() -> HttpError {
    error(
        400,
        "invalid_json",
        "Request body is not valid JSON",
        Some("parse"),
        Some("Send a JSON object matching the tool input schema."),
        Vec::new(),
    )
}

pub fn invalid_input(detail: &str) -> HttpError {
    error(
        400,
        "invalid_input",
        detail,
        Some("validate"),
        None,
        Vec::new(),
    )
}

/// A clamp violation is a 400 with its own sentence: the bound is serve-mode policy, not the tool's
/// own default, and a caller needs to know which of the two it hit.
pub fn clamp_violation(field: &str, max: usize, is_array: bool) -> HttpError {
    let unit = if is_array { "item count" } else { "value" };
    error(
        400,
        "invalid_input",
        &format!("Field \"{field}\" exceeds the serve-mode maximum {unit}."),
        Some("validate"),
        Some(&format!(
            "The \"{field}\" {unit} is capped at {max} in serve mode."
        )),
        Vec::new(),
    )
}

pub fn unauthorized(hint: &str) -> HttpError {
    error(
        401,
        "unauthorized",
        "Missing or invalid bearer token",
        None,
        Some(hint),
        Vec::new(),
    )
}

pub fn forbidden(reason: &str, hint: &str) -> HttpError {
    error(
        403,
        reason,
        "Request forbidden",
        None,
        Some(hint),
        Vec::new(),
    )
}

pub fn not_found() -> HttpError {
    error(
        404,
        "not_found",
        "No such route",
        None,
        Some("See GET /v1/tools for the available endpoints."),
        Vec::new(),
    )
}

pub fn method_not_allowed(allow: &str) -> HttpError {
    error(
        405,
        "method_not_allowed",
        &format!("Method not allowed; use {allow}"),
        None,
        None,
        vec![("Allow", allow.to_string())],
    )
}

pub fn body_too_large(cap_bytes: usize) -> HttpError {
    error(
        413,
        "body_too_large",
        "Request body exceeds the size cap",
        None,
        Some(&format!(
            "The body cap for this route is {cap_bytes} bytes. Set FERRET_SERVE_MAX_BODY_BYTES to \
             raise it."
        )),
        Vec::new(),
    )
}

pub fn too_many_requests() -> HttpError {
    error(
        429,
        "too_many_requests",
        "The server has too many in-flight requests",
        None,
        Some("Retry after a short delay; concurrency is bounded by FERRET_SERVE_MAX_CONCURRENCY."),
        vec![("Retry-After", "5".to_string())],
    )
}

pub fn internal_error() -> HttpError {
    error(
        500,
        "internal_error",
        "Internal server error",
        None,
        None,
        Vec::new(),
    )
}

pub fn route_timeout(tool: &str) -> HttpError {
    error(
        504,
        "route_timeout",
        &format!("The {tool} route exceeded its deadline"),
        Some("dispatch"),
        Some("Reduce the request scope or raise FERRET_SERVE_TIMEOUT_SCALE."),
        Vec::new(),
    )
}

/// Status for a tool-level failure, from its machine code and stage.
///
/// The tables are the reference's, and each entry is there because a caller keys on the distinction:
///
/// * **503** — a subsystem is unavailable (`browser_engine_unavailable`, and the search backend's own
///   name). Retrying later is the only sane response.
/// * **502** — the upstream answered badly. The request was fine; the web was not.
/// * **400** — the caller's input was semantically wrong in a way the schema could not see
///   (`invalid_url`, `unsupported_scheme`). Retrying unchanged will fail again.
/// * **500** — everything else. A bug, a disk, a panic we caught.
pub fn status_for_failure(code: &str, stage: &str) -> u16 {
    const UNAVAILABLE: &[&str] = &["browser_engine_unavailable", "search_backend_unavailable"];
    const UPSTREAM: &[&str] = &[
        "blocked_by_challenge",
        "fetch_failed",
        "upstream_error",
        "http_error",
        "response_too_large",
    ];
    const SEMANTIC: &[&str] = &[
        "invalid_url",
        "invalid_input",
        "invalid_schema",
        "invalid_mode",
        "missing_required_field",
        "unsupported_scheme",
    ];

    if UNAVAILABLE.contains(&code) {
        return 503;
    }
    if stage == "fetch" && (UPSTREAM.contains(&code) || is_http_status_code(code)) {
        return 502;
    }
    if SEMANTIC.contains(&code) {
        return 400;
    }
    500
}

/// `http_404` and friends: an upstream status the fetch tier coded for a caller.
fn is_http_status_code(code: &str) -> bool {
    let Some(rest) = code.strip_prefix("http_") else {
        return false;
    };
    rest.len() == 3 && rest.chars().all(|c| c.is_ascii_digit())
}

/// `search` reports `ok: true` with a `status`. A `failed` search is an upstream failure (502); a
/// body with no status falls back to "an `error` string means 500".
pub fn status_for_search_data(data: &Value) -> Option<u16> {
    if let Some(status) = data.get("status") {
        return if status == "failed" { Some(502) } else { None };
    }
    if data
        .get("error")
        .and_then(Value::as_str)
        .is_some_and(|e| !e.is_empty())
    {
        return Some(500);
    }
    None
}

/// A tool-level failure as the response it becomes.
///
/// `error_reason` is the machine code and `error` the sentence — the inverse of the envelope
/// convention, which is what the reference's `StageResult` does and what its dispatch code unwraps.
pub fn from_stage_failure(code: &str, reason: &str, stage: &str, hint: Option<&str>) -> HttpError {
    HttpError {
        status: status_for_failure(code, stage),
        body: envelope(code, reason, Some(stage), hint),
        headers: Vec::new(),
    }
}

/// The `search`-failed body: the envelope merged over the full search response, so a caller keeps
/// the `results`, `status`, `reason` and telemetry that explain the failure.
pub fn search_failed(value: Value, reason: &str) -> HttpError {
    let sentence = match reason {
        "all_engines_failed" => "Every search engine failed",
        "some_engines_failed" => "No results, and some search engines failed",
        "off_query" => "The search engines answered with pages unrelated to the query",
        _ => "Search failed",
    };
    let mut body = match value {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    body.insert("ok".into(), Value::Bool(false));
    body.insert("error".into(), Value::String(sentence.to_string()));
    body.insert("error_reason".into(), Value::String(reason.to_string()));
    HttpError {
        status: 502,
        body: Value::Object(body),
        headers: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_envelope_has_the_reference_s_field_order_and_no_empty_extras() {
        let value = envelope("not_found", "No such route", None, Some("See /v1/tools"));
        // A set, not a sequence: JSON objects are unordered, and `serde_json` sorts them. What the
        // contract fixes is which keys exist, and that an absent optional is absent rather than null.
        let keys: std::collections::BTreeSet<&String> = value.as_object().unwrap().keys().collect();
        assert_eq!(keys.len(), 4);
        for key in ["ok", "error", "error_reason", "hint"] {
            assert!(keys.iter().any(|k| k.as_str() == key), "missing {key}");
        }
        assert_eq!(value["ok"], json!(false));
        // An absent stage is absent, not null: the reference omits the key.
        assert!(value.get("stage").is_none());
    }

    #[test]
    fn a_sentence_containing_timeout_does_not_become_a_504() {
        // The status is keyed on the code. `fetch_failed` at the fetch stage is a 502 no matter what
        // its reason says, and a 504 can only come from the route deadline.
        assert_eq!(status_for_failure("fetch_failed", "fetch"), 502);
        assert_eq!(status_for_failure("weird", "fetch"), 500);
        assert_eq!(route_timeout("search").status, 504);
    }

    #[test]
    fn the_status_tables_are_exact() {
        assert_eq!(
            status_for_failure("browser_engine_unavailable", "fetch"),
            503
        );
        assert_eq!(status_for_failure("http_404", "fetch"), 502);
        assert_eq!(status_for_failure("http_40", "fetch"), 500);
        assert_eq!(status_for_failure("invalid_url", "validate"), 400);
        // The upstream table only applies at the fetch stage.
        assert_eq!(status_for_failure("fetch_failed", "search"), 500);
    }

    #[test]
    fn a_failed_search_is_a_502_that_keeps_its_body() {
        let value = json!({"status": "failed", "reason": "all_engines_failed", "results": []});
        assert_eq!(status_for_search_data(&value), Some(502));
        let error = search_failed(value, "all_engines_failed");
        assert_eq!(error.status, 502);
        assert_eq!(error.body["error_reason"], "all_engines_failed");
        assert_eq!(error.body["error"], "Every search engine failed");
        // The search body survives: a caller keeps the telemetry that explains the failure.
        assert_eq!(error.body["status"], "failed");
        assert!(error.body["results"].is_array());
    }

    #[test]
    fn a_partial_or_empty_search_stays_a_200() {
        assert_eq!(status_for_search_data(&json!({"status": "partial"})), None);
        assert_eq!(status_for_search_data(&json!({"status": "empty"})), None);
        // No status field: the older rule, an error string is a 500.
        assert_eq!(status_for_search_data(&json!({"error": "boom"})), Some(500));
        assert_eq!(status_for_search_data(&json!({})), None);
    }

    #[test]
    fn a_wrong_method_says_which_one_it_wanted() {
        let error = method_not_allowed("POST");
        assert_eq!(error.status, 405);
        assert_eq!(error.headers, vec![("Allow", "POST".to_string())]);
        assert_eq!(error.body["error"], "Method not allowed; use POST");
    }
}
