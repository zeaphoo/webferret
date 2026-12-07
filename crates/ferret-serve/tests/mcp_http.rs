//! MCP over StreamableHTTP, against a real socket.
//!
//! The router tests are offline by design; this one is the opposite, because the point is the
//! protocol handshake the daemon delegates to `rmcp`: an unauthenticated caller is refused before a
//! session exists, an initialized session can list the eight tools, the wrong method is a 405, and
//! the legacy `/sse` path stays an honest 404.
//!
//! `docs/spec/serve-mcp.md` is the written form.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use ferret_config::Config;
use ferret_serve::{AuthContext, HealthSource, TOOLS};

const TOKEN: &str = "mcp-test-token";

/// A daemon bound to a kernel-chosen port.
///
/// The runtime is created explicitly and the blocking client calls happen on the test's own thread:
/// the daemon's acceptor lives on the runtime's workers, so a blocking socket read here cannot starve
/// it. (Doing this inside `#[tokio::test]`'s current-thread runtime deadlocks on the first bind.)
fn test_server(rt: &tokio::runtime::Runtime) -> ferret_serve::Serving {
    let dir = std::env::temp_dir().join(format!(
        "ferret-serve-mcp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let mut config = Config::load_with(&Default::default(), None).expect("config");
    config.data_dir = dir;
    config.cache_enabled = false;

    let http = ferret_http::HttpClient::new(&config).expect("client");
    let fetcher = Arc::new(ferret_fetch::Fetcher::new(http, &config));
    let search = Arc::new(ferret_search::SearchService::new(Vec::new(), &config));
    let server = Arc::new(ferret_mcp::WebferretServer::new(search, fetcher));
    let auth = AuthContext {
        token: Some(TOKEN.to_string()),
        bind_is_loopback: true,
        allow_unauthenticated: false,
        bind_host: "127.0.0.1".to_string(),
    };
    let health = HealthSource::for_config(&config);

    rt.block_on(async move {
        ferret_serve::serve("127.0.0.1", 0, server, auth, health)
            .await
            .expect("bind")
    })
}

struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The JSON-RPC payload, whether the transport answered with JSON or SSE.
    fn payload(&self) -> serde_json::Value {
        if self
            .header("content-type")
            .is_some_and(|value| value.contains("event-stream"))
        {
            for line in self.body.lines() {
                if let Some(data) = line.strip_prefix("data: ")
                    && let Ok(value) = serde_json::from_str(data)
                {
                    return value;
                }
            }
            panic!("no SSE data frame in: {}", self.body);
        }
        serde_json::from_str(&self.body)
            .unwrap_or_else(|error| panic!("not JSON ({error}): {}", self.body))
    }
}

/// One HTTP/1.1 request over a fresh connection, read to EOF (the server is told to close).
fn call(
    base: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> HttpResponse {
    let addr = base.trim_start_matches("http://");
    let mut stream = TcpStream::connect(addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if let Some(body) = body {
        request.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
        request.push_str("\r\n");
        request.push_str(body);
    } else {
        request.push_str("\r\n");
    }
    stream.write_all(request.as_bytes()).expect("write");
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let raw = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("no status line in: {raw}"));
    let headers = lines
        .filter_map(|line| line.split_once(": "))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.to_string()))
        .collect();
    HttpResponse {
        status,
        headers,
        body: body.to_string(),
    }
}

const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"ferret-test","version":"0.0.0"}}}"#;

fn accept() -> Vec<(&'static str, &'static str)> {
    vec![
        ("accept", "application/json, text/event-stream"),
        ("authorization", "Bearer mcp-test-token"),
    ]
}

#[test]
fn a_session_initializes_lists_the_tools_and_ends_cleanly() {
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let serving = test_server(&rt);
    let base = serving.base_url().to_string();

    // No token: refused before a session exists.
    let refused = call(&base, "POST", "/mcp", &[], Some(INITIALIZE));
    assert_eq!(refused.status, 401, "{}", refused.body);

    let initialized = call(&base, "POST", "/mcp", &accept(), Some(INITIALIZE));
    assert_eq!(initialized.status, 200, "{}", initialized.body);
    let session = initialized
        .header("mcp-session-id")
        .expect("a session id")
        .to_string();
    let payload = initialized.payload();
    assert_eq!(
        payload["result"]["serverInfo"]["name"], "webferret",
        "{payload}"
    );

    let session_header = [("mcp-session-id", session.as_str())];
    let mut headers = accept();
    headers.extend_from_slice(&session_header);
    let ready = call(
        &base,
        "POST",
        "/mcp",
        &headers,
        Some(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
    );
    assert!(
        ready.status == 200 || ready.status == 202,
        "initialized notification: {} {}",
        ready.status,
        ready.body
    );

    let listed = call(
        &base,
        "POST",
        "/mcp",
        &headers,
        Some(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#),
    );
    assert_eq!(listed.status, 200, "{}", listed.body);
    let payload = listed.payload();
    let names: Vec<&str> = payload["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(names.len(), TOOLS.len(), "{names:?}");
    for tool in TOOLS {
        assert!(names.contains(tool), "{tool} missing from {names:?}");
    }

    let ended = call(&base, "DELETE", "/mcp", &headers, None);
    assert!(
        matches!(ended.status, 200 | 202 | 204),
        "delete: {} {}",
        ended.status,
        ended.body
    );

    drop(serving);
}

#[test]
fn the_wrong_method_and_the_legacy_transport_are_refused() {
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let serving = test_server(&rt);
    let base = serving.base_url().to_string();

    let wrong = call(&base, "PUT", "/mcp", &accept(), Some("{}"));
    assert_eq!(wrong.status, 405, "{}", wrong.body);
    assert!(
        wrong
            .header("allow")
            .is_some_and(|allow| allow.contains("POST")),
        "{:?}",
        wrong.headers
    );

    let legacy = call(&base, "GET", "/sse", &accept(), None);
    assert_eq!(legacy.status, 404, "{}", legacy.body);

    drop(serving);
}
