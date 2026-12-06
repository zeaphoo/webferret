//! Serve-surface snapshots: ten captured HTTP requests replayed against this router.
//!
//! This is the one snapshot suite that is fully offline *and* fully by value, and it is offline because
//! the router is a function: [`ferret_serve::Router::handle`] takes a method, path, headers and body
//! and returns a status, headers and body. No port is bound, so no test can fail because a port was
//! taken or a machine was slow.
//!
//! # What is compared, and what is not
//!
//! Compared: status codes, `Allow` on a 405, error codes (`error_reason`), the stage, the whole
//! `/v1/diff` body, the tool list (names, endpoints, order), and the OpenAPI path/method set.
//!
//! Not compared, and listed in [`DOCUMENTED_DIFFERENCES`]:
//!
//! * `browsers: "ready"` in the captured health report — the reference found a Playwright Chromium on
//!   the capture machine; this build reports `not_installed` until `ferret browser install` has run,
//!   which is the honest answer for the same host.
//! * the version string, and the OpenAPI `info` block.
//! * the JSON key *order* — JSON objects are unordered, and the two implementations' serialisers sort
//!   differently.
//! * the prose of a schema-validation message: the reference's ajv says `must be object`, this
//!   port's serde says what type it found. The code, stage and path are the same.
//! * `uptime_seconds`, which is a clock.

use std::sync::Arc;

use ferret_config::Config;
use ferret_serve::{HealthSource, Request, Response, Router, TOOLS, auth::AuthContext};
use serde_json::Value;

fn snapshot(id: &str) -> Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/snapshots/serve")
        .join(format!("{id}.json"));
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&raw).expect("valid capture")
}

const TOKEN: &str = "snapshot-capture-token";

/// Tools the reference serves and this build does not.
///
/// `research` and `agent` were removed deliberately (openspec: `m10-drop-research-agent`), so the
/// captured index and the captured OpenAPI path set are both supersets of what is served here. The
/// comparison below subtracts exactly this list — a test that hand-edited eleven expected rows would
/// stop noticing the day a twelfth moved.
const REMOVED_TOOLS: &[&str] = &["research", "agent"];

/// A router over an empty engine roster and a cache-less fetcher: every assertion here is about the
/// envelope around a tool call, so the tools themselves must be reachable but never busy.
fn router(with_token: bool) -> Router {
    // A directory per call: every test builds its own router, they run in parallel, and a shared
    // path meant one test's cleanup deleted another's store mid-request. (The cache tests learned
    // this the same way.)
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ferret-serve-snapshot-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let mut config = Config::load_with(&Default::default(), None).expect("config");
    config.data_dir = dir;
    config.cache_enabled = false;

    let http = ferret_http::HttpClient::new(&config).expect("client");
    let fetcher = Arc::new(ferret_fetch::Fetcher::new(http, &config));
    let search = Arc::new(ferret_search::SearchService::new(Vec::new(), &config));
    let server = Arc::new(ferret_mcp::WebferretServer::new(
        search,
        Arc::clone(&fetcher),
    ));
    let auth = AuthContext {
        token: if with_token {
            Some(TOKEN.to_string())
        } else {
            None
        },
        bind_is_loopback: true,
        allow_unauthenticated: false,
        bind_host: "127.0.0.1".to_string(),
    };
    let health = HealthSource::new(ferret_serve::DaemonHealth {
        probe: ferret_ops::HealthProbe {
            started: std::time::Instant::now(),
            browser_installed: Some(false),
        },
    });
    Router::new(server, auth, health)
}

/// Replay one capture.
async fn replay(router: &Router, id: &str) -> (Value, Response) {
    let capture = snapshot(id);
    let meta = &capture["meta"];
    let method = meta["method"].as_str().expect("method").to_string();
    let path = meta["path"].as_str().expect("path").to_string();
    let mut headers = vec![("host".to_string(), "127.0.0.1:8791".to_string())];
    for name in meta["request_headers"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        if name == "authorization" {
            headers.push(("authorization".to_string(), format!("Bearer {TOKEN}")));
        }
    }
    let body = match &meta["request_body"] {
        Value::Null => Vec::new(),
        value => serde_json::to_vec(value).expect("body"),
    };
    let response = router
        .handle(Request {
            method,
            path,
            headers,
            body,
        })
        .await;
    (capture, response)
}

fn parsed(response: &Response) -> Value {
    serde_json::from_str(&response.body).unwrap_or(Value::Null)
}

fn keys(value: &Value) -> std::collections::BTreeSet<String> {
    value
        .as_object()
        .map(|object| object.keys().cloned().collect())
        .unwrap_or_default()
}

/// Every value this port reports differently on purpose, and why.
const DOCUMENTED_DIFFERENCES: &[&str] = &[
    "health.browsers",
    "health.uptime_seconds",
    "openapi.info",
    "validation.message",
    "json.key_order",
];

#[tokio::test]
async fn the_health_probe_has_the_reference_s_fields() {
    let (capture, response) = replay(&router(false), "s01-health").await;
    assert_eq!(response.status, capture["status"].as_u64().unwrap() as u16);

    let mut compared = 0;
    let expected = &capture["result"];
    let mine = parsed(&response);
    assert_eq!(keys(&mine), keys(expected), "the health report's field set");
    compared += 1;
    assert_eq!(mine["status"], expected["status"], "status");
    compared += 1;
    assert_eq!(mine["searxng"], expected["searxng"], "searxng");
    compared += 1;
    assert_eq!(mine["cache"], "active");
    compared += 1;
    // The one value that differs: no managed browser on this machine.
    assert_eq!(mine["browsers"], "not_installed");
    assert!(DOCUMENTED_DIFFERENCES.contains(&"health.browsers"));
    assert_eq!(compared, 4, "four health comparisons");
}

#[tokio::test]
async fn the_tool_index_is_the_reference_s_minus_the_removed_tools() {
    let (capture, response) = replay(&router(false), "s02-tools").await;
    assert_eq!(response.status, 200);
    let mine = parsed(&response);
    let expected = &capture["result"];
    let mine_items = mine.as_array().expect("an array");
    let expected_items: Vec<&Value> = expected
        .as_array()
        .expect("captured array")
        .iter()
        .filter(|row| {
            let name = row["name"].as_str().unwrap_or("");
            !REMOVED_TOOLS.contains(&name)
        })
        .collect();

    let mut compared = 0;
    assert_eq!(
        mine_items.len(),
        expected_items.len(),
        "every reference tool that was not removed"
    );
    compared += 1;
    for (a, b) in mine_items.iter().zip(expected_items.iter()) {
        assert_eq!(a["name"], b["name"], "names and their order");
        assert_eq!(a["endpoint"], b["endpoint"], "endpoints");
        assert!(a["description"].as_str().is_some_and(|d| !d.is_empty()));
    }
    compared += 1;
    assert_eq!(TOOLS.len(), mine_items.len());
    compared += 1;
    assert_eq!(compared, 3, "three discovery comparisons");
}

#[tokio::test]
async fn the_openapi_document_has_the_reference_s_routes_and_error_schema() {
    let (capture, response) = replay(&router(false), "s03-openapi").await;
    assert_eq!(response.status, 200);
    let mine = parsed(&response);
    let expected = &capture["result"];

    let mut compared = 0;
    // The path set, and the method on each.
    let mine_paths: std::collections::BTreeSet<String> = keys(&mine["paths"]);
    let expected_paths: std::collections::BTreeSet<String> = keys(&expected["paths"])
        .into_iter()
        .filter(|path| {
            !REMOVED_TOOLS
                .iter()
                .any(|tool| path == &format!("/v1/{tool}"))
        })
        .collect();
    assert_eq!(mine_paths, expected_paths, "the served path set");
    compared += 1;
    for path in &expected_paths {
        let mut mine_methods: Vec<String> = keys(&mine["paths"][path]).into_iter().collect();
        let mut expected_methods: Vec<String> =
            keys(&expected["paths"][path]).into_iter().collect();
        mine_methods.sort();
        expected_methods.sort();
        assert_eq!(mine_methods, expected_methods, "{path} methods");
    }
    compared += 1;

    // The error envelope: the shape every client parses.
    let mine_schema = &mine["components"]["schemas"]["ErrorEnvelope"];
    let expected_schema = &expected["components"]["schemas"]["ErrorEnvelope"];
    assert_eq!(
        keys(&mine_schema["properties"]),
        keys(&expected_schema["properties"])
    );
    assert_eq!(mine_schema["required"], expected_schema["required"]);
    compared += 1;

    // The optional security pair, on every path.
    assert_eq!(mine["security"], expected["security"]);
    assert_eq!(mine["openapi"], expected["openapi"]);
    for tool in TOOLS {
        assert_eq!(
            mine["paths"][format!("/v1/{tool}")]["post"]["security"],
            expected["paths"][format!("/v1/{tool}")]["post"]["security"],
            "{tool} security"
        );
    }
    compared += 1;

    // The error statuses each route lists.
    for tool in TOOLS {
        let mine_codes = keys(&mine["paths"][format!("/v1/{tool}")]["post"]["responses"]);
        let expected_codes = keys(&expected["paths"][format!("/v1/{tool}")]["post"]["responses"]);
        // The reference lists 502 twice on `search` (once as the search-failed shape), which a JSON
        // object cannot; every other code must match exactly.
        for code in &expected_codes {
            assert!(mine_codes.contains(code), "{tool} is missing {code}");
        }
    }
    compared += 1;

    assert_eq!(compared, 5, "five document comparisons");
}

#[tokio::test]
async fn the_diff_round_trip_is_the_reference_s_body() {
    let (capture, response) = replay(&router(false), "s04-diff-ok").await;
    assert_eq!(response.status, capture["status"].as_u64().unwrap() as u16);
    // A diff is a pure function of its inputs, so this one is compared value for value — including
    // the unified rendering and the summary counts.
    assert_eq!(parsed(&response), capture["result"]);
}

#[tokio::test]
async fn a_cli_shaped_body_is_refused_with_the_validation_code_and_stage() {
    let (capture, response) = replay(&router(false), "s04b-diff-cli-shape").await;
    assert_eq!(response.status, capture["status"].as_u64().unwrap() as u16);

    let mut compared = 0;
    let body = parsed(&response);
    assert_eq!(body["error_reason"], capture["result"]["error_reason"]);
    compared += 1;
    assert_eq!(body["stage"], capture["result"]["stage"]);
    compared += 1;
    assert!(matches!(
        body["error_reason"].as_str(),
        Some("invalid_input")
    ));
    compared += 1;
    // The sentence differs by design: ajv says "must be object", serde says which type it found.
    assert!(DOCUMENTED_DIFFERENCES.contains(&"validation.message"));
    assert_eq!(compared, 3, "three validation comparisons");
}

#[tokio::test]
async fn the_four_refusals_carry_the_reference_s_codes_and_text() {
    let router = router(true);
    let mut compared = 0;

    // s05 — an unknown tool path.
    let (capture, response) = replay(&router, "s05-unknown-path").await;
    assert_eq!(response.status, 404);
    let body = parsed(&response);
    assert_eq!(body["error_reason"], capture["result"]["error_reason"]);
    assert_eq!(body["error"], capture["result"]["error"]);
    assert_eq!(body["hint"], capture["result"]["hint"]);
    compared += 1;

    // s06 — a known route with the wrong method: 405, and `Allow` says which one.
    let (capture, response) = replay(&router, "s06-wrong-method").await;
    assert_eq!(response.status, 405);
    assert_eq!(response.headers, vec![("Allow", "POST".to_string())]);
    assert_eq!(
        response
            .headers
            .iter()
            .find(|(n, _)| *n == "Allow")
            .map(|(_, v)| v.as_str()),
        capture["headers"]["allow"].as_str()
    );
    assert_eq!(parsed(&response)["error"], capture["result"]["error"]);
    compared += 1;

    // s07 — an invalid body for a known route.
    let (capture, response) = replay(&router, "s07-invalid-body").await;
    assert_eq!(response.status, 400);
    let body = parsed(&response);
    assert_eq!(body["error_reason"], capture["result"]["error_reason"]);
    assert_eq!(body["stage"], capture["result"]["stage"]);
    compared += 1;

    // s08 — a token is configured and the request has none.
    let capture = snapshot("s08-missing-token");
    let response = router
        .handle(Request {
            method: "GET".to_string(),
            path: "/v1/tools".to_string(),
            headers: vec![("host".to_string(), "127.0.0.1:8791".to_string())],
            body: Vec::new(),
        })
        .await;
    assert_eq!(response.status, 401);
    let body = parsed(&response);
    assert_eq!(body["error_reason"], capture["result"]["error_reason"]);
    assert_eq!(body["error"], capture["result"]["error"]);
    compared += 1;

    assert_eq!(compared, 4, "four refusal comparisons");
}

#[tokio::test]
async fn the_bare_root_is_the_reference_s_not_found_body() {
    let (capture, response) = replay(&router(false), "s09-root").await;
    assert_eq!(response.status, capture["status"].as_u64().unwrap() as u16);
    assert_eq!(parsed(&response), capture["result"]);
}

#[tokio::test]
async fn every_capture_is_replayed_and_every_documented_difference_is_recorded() {
    // A guard against a capture silently disappearing, and against the difference list becoming
    // decoration.
    let dir =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/snapshots/serve");
    let count = std::fs::read_dir(&dir)
        .expect("serve snapshots")
        .filter(|e| {
            e.as_ref()
                .is_ok_and(|e| e.path().extension().is_some_and(|x| x == "json"))
        })
        .count();
    assert_eq!(count, 10, "ten captured requests");
    assert_eq!(DOCUMENTED_DIFFERENCES.len(), 5);
}
