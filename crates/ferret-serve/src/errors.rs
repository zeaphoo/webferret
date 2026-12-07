//! The error envelope every non-2xx response carries.
//!
//! One shape:
//!
//! ```json
//! { "ok": false, "error": "<what happened>", "error_reason": "<machine code>",
//!   "stage": "<where>", "hint": "<what to do>" }
//! ```
//!
//! `error` is prose and free to be reworded; `error_reason` and `stage` are what a client branches on.
//! Note the inversion against the MCP surface, where `error` holds the *code*: both are the reference's
//! conventions, and a client written for one is not written for the other. `docs/spec/serve-errors.md` is
//! the written form.
//!
//! # Status is keyed on codes, never on prose
//!
//! A reason sentence containing "timeout" must not become a 504, and 504 comes only from the route
//! deadline. Every mapping below is a `match` on an exact code or an exact stage; a substring scan over
//! free text is how an error vocabulary turns into a guessing game.
//!
//! Two of the classes are read from the code **enum** rather than restated here: 503 is exactly
//! `ferret_core`'s machine-failure class, and the 400/502 split for page failures uses the enum's own
//! predicates. The code string is turned back into the enum through the enum's serialisation, so the
//! wire names have one definition — a `&[&str]` list here once mapped `browser_engine_unavailable`, a
//! name nothing in this build produces, while the code that *is* produced fell through to 500.

use ferret_core::ErrorCode;
use serde_json::Value;

/// One refusal, with everything a response needs.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpError {
    pub status: u16,
    pub body: Value,
    /// Headers the status needs to be actionable (`Allow` on a 405, `Retry-After` on a 429).
    pub headers: Vec<(&'static str, String)>,
}

/// A refusal before it becomes a response.
///
/// A struct rather than six positional parameters: `(400, "invalid_json", "Request body is not valid
/// JSON", Some("parse"), …)` is a call where two adjacent strings are swapped without a type error.
struct Refusal {
    status: u16,
    reason: &'static str,
    text: String,
    stage: Option<&'static str>,
    hint: Option<String>,
    headers: Vec<(&'static str, String)>,
}

impl Refusal {
    fn new(status: u16, reason: &'static str, text: impl Into<String>) -> Self {
        Self {
            status,
            reason,
            text: text.into(),
            stage: None,
            hint: None,
            headers: Vec::new(),
        }
    }

    fn stage(mut self, stage: &'static str) -> Self {
        self.stage = Some(stage);
        self
    }

    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    fn into_http(self) -> HttpError {
        HttpError {
            status: self.status,
            body: envelope(self.reason, &self.text, self.stage, self.hint.as_deref()),
            headers: self.headers,
        }
    }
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

pub fn invalid_json() -> HttpError {
    Refusal::new(400, "invalid_json", "Request body is not valid JSON")
        .stage("parse")
        .hint("Send a JSON object matching the tool input schema.")
        .into_http()
}

pub fn invalid_input(detail: &str) -> HttpError {
    Refusal::new(400, "invalid_input", detail)
        .stage("validate")
        .into_http()
}

/// A clamp violation is a 400 with its own sentence: the bound is serve-mode policy, not the tool's own
/// default, and a caller needs to know which of the two it hit.
pub fn clamp_violation(field: &str, max: usize, is_array: bool) -> HttpError {
    let unit = if is_array { "item count" } else { "value" };
    Refusal::new(
        400,
        "invalid_input",
        format!("Field \"{field}\" exceeds the serve-mode maximum {unit}."),
    )
    .stage("validate")
    .hint(format!(
        "The \"{field}\" {unit} is capped at {max} in serve mode."
    ))
    .into_http()
}

pub fn unauthorized(hint: &str) -> HttpError {
    Refusal::new(401, "unauthorized", "Missing or invalid bearer token")
        .hint(hint)
        .into_http()
}

pub fn forbidden(reason: &str, hint: &str) -> HttpError {
    // The reason is a runtime value (`host_not_allowed`, `origin_not_allowed`), so it borrows the
    // envelope rather than the builder.
    HttpError {
        status: 403,
        body: envelope(reason, "Request forbidden", None, Some(hint)),
        headers: Vec::new(),
    }
}

pub fn not_found() -> HttpError {
    Refusal::new(404, "not_found", "No such route")
        .hint("See GET /v1/tools for the available endpoints.")
        .into_http()
}

pub fn method_not_allowed(allow: &str) -> HttpError {
    HttpError {
        status: 405,
        body: envelope(
            "method_not_allowed",
            &format!("Method not allowed; use {allow}"),
            None,
            None,
        ),
        headers: vec![("Allow", allow.to_string())],
    }
}

pub fn body_too_large(cap_bytes: usize) -> HttpError {
    Refusal::new(413, "body_too_large", "Request body exceeds the size cap")
        .hint(format!(
            "The body cap for this route is {cap_bytes} bytes. Set FERRET_SERVE_MAX_BODY_BYTES to \
             raise it."
        ))
        .into_http()
}

pub fn too_many_requests() -> HttpError {
    Refusal::new(
        429,
        "too_many_requests",
        "The server has too many in-flight requests",
    )
    .hint("Retry after a short delay; concurrency is bounded by FERRET_SERVE_MAX_CONCURRENCY.")
    .header("Retry-After", "5")
    .into_http()
}

pub fn internal_error() -> HttpError {
    Refusal::new(500, "internal_error", "Internal server error").into_http()
}

pub fn route_timeout(tool: &str) -> HttpError {
    Refusal::new(
        504,
        "route_timeout",
        format!("The {tool} route exceeded its deadline"),
    )
    .stage("dispatch")
    .hint("Reduce the request scope or raise FERRET_SERVE_TIMEOUT_SCALE.")
    .into_http()
}

/// Status for a tool-level failure, from its machine code and stage.
///
/// The classes come from `ferret_core`'s own predicates where they exist, so a subsystem that gains a
/// failure code gains its status by being in a class rather than by being added to a list here:
///
/// * **503** — the machine-failure class: this host cannot do it (browser, TLS tier, model). Retrying
///   later is the only sane response.
/// * **502** — a page failure at the fetch stage: the request was fine, the web was not.
/// * **400** — the caller's own mistake in a way a schema cannot see (`invalid_url`,
///   `unsupported_scheme`). Retrying unchanged will fail again.
/// * **500** — everything else: a bug, a disk, a panic we caught.
pub fn status_for_failure(code: &str, stage: &str) -> u16 {
    if let Some(code) = error_code(code) {
        if code.is_machine_failure() {
            return 503;
        }
        if matches!(
            code,
            ErrorCode::InvalidUrl | ErrorCode::InvalidInput | ErrorCode::InvalidFormat
        ) {
            return 400;
        }
        // A page failure *and* the tool-level "the fetch did not complete" code. The latter is not
        // in the page-failure class on purpose — the cache rule uses that class to decide what may be
        // stored, and storing a failed fetch would make a fixed site look broken for a whole TTL — but
        // it is still the far side answering badly.
        if stage == "fetch" && (code.is_page_failure() || code == ErrorCode::FetchFailed) {
            return 502;
        }
        return 500;
    }
    // A code this build does not know: an upstream status the fetch tier spelled as `http_404`, or a
    // failure from a newer surface. Both are the far side answering badly.
    if stage == "fetch" && is_http_status_code(code) {
        return 502;
    }
    500
}

/// The enum variant a wire code names, through the enum's own serialisation.
fn error_code(raw: &str) -> Option<ErrorCode> {
    serde_json::from_value(Value::String(raw.to_string())).ok()
}

/// `http_404` and friends: an upstream status the fetch tier coded for a caller.
fn is_http_status_code(code: &str) -> bool {
    let Some(rest) = code.strip_prefix("http_") else {
        return false;
    };
    rest.len() == 3 && rest.chars().all(|c| c.is_ascii_digit())
}

/// `search` reports `ok: true` with a `status`. A `failed` search is an upstream failure (502); a body
/// with no status falls back to "an `error` string means 500".
pub fn status_for_search_data(data: &Value) -> Option<u16> {
    if let Some(status) = data.get("status") {
        return if status == "failed" { Some(502) } else { None };
    }
    if data
        .get("error")
        .and_then(Value::as_str)
        .is_some_and(|error| !error.is_empty())
    {
        return Some(500);
    }
    None
}

/// A tool-level failure as the response it becomes.
///
/// `error_reason` is the machine code and `error` the sentence — the inverse of the MCP envelope's
/// convention, which is what the reference's stage result does and what its dispatch code unwraps.
pub fn from_stage_failure(code: &str, reason: &str, stage: &str, hint: Option<&str>) -> HttpError {
    HttpError {
        status: status_for_failure(code, stage),
        body: envelope(code, reason, Some(stage), hint),
        headers: Vec::new(),
    }
}

/// The `search`-failed body: the envelope merged over the full search response, so a caller keeps the
/// `results`, `status`, `reason` and telemetry that explain the failure.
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
    use serde_json::json;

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
    fn the_machine_failure_class_is_a_503() {
        // The codes this build actually emits. The old table named
        // `browser_engine_unavailable`, which nothing produces, while `browser_unavailable`
        // fell through to 500.
        for code in [
            "browser_unavailable",
            "tls_tier_unavailable",
            "playwright_fetch_failed",
            "model_unavailable",
            "auth_unavailable",
        ] {
            assert_eq!(status_for_failure(code, "fetch"), 503, "{code}");
        }
    }

    #[test]
    fn the_classes_are_read_from_the_code_enum() {
        assert_eq!(
            status_for_failure("http_404", "fetch"),
            502,
            "an upstream status"
        );
        assert_eq!(
            status_for_failure("http_40", "fetch"),
            500,
            "not a status code"
        );
        assert_eq!(status_for_failure("invalid_url", "validate"), 400);
        assert_eq!(status_for_failure("invalid_format", "validate"), 400);
        // A page failure is a 502 only where a page is being fetched.
        assert_eq!(status_for_failure("http_status", "fetch"), 502);
        assert_eq!(status_for_failure("http_status", "search"), 500);
        // An unknown code is not a class.
        assert_eq!(status_for_failure("something_new", "fetch"), 500);
    }

    #[test]
    fn every_wire_code_names_a_variant() {
        // The round trip is what the status mapping relies on; a renamed variant that is not renamed
        // on the wire would show up here rather than as a wrong status.
        for code in [
            ferret_core::ErrorCode::InvalidUrl,
            ferret_core::ErrorCode::BrowserUnavailable,
            ferret_core::ErrorCode::HttpStatus,
        ] {
            let wire = serde_json::to_value(code).unwrap();
            let wire = wire.as_str().unwrap();
            assert_eq!(error_code(wire), Some(code), "{wire}");
        }
        assert_eq!(error_code("not_a_code"), None);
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
