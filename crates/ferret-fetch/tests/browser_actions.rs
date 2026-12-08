//! Browser interaction, end to end: actions, a screenshot, and a borrowed session.
//!
//! Ignored by default because it launches a real browser. Run it after
//! `ferret browser install` (or with `FERRET_BROWSER_PATH` set):
//!
//! ```text
//! cargo test -p ferret-fetch --test browser_actions -- --ignored --nocapture
//! ```

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use ferret_config::Config;
use ferret_core::types::fetch::{BrowserAction, ScrollDirection};
use ferret_fetch::browser::BrowserManager;
use ferret_fetch::browser::session::{RenderOptions, launch};

fn config() -> Config {
    Config {
        data_dir: std::env::temp_dir()
            .join(format!("ferret-browser-actions-{}", std::process::id())),
        ..Config::default()
    }
}

fn short_options() -> RenderOptions {
    RenderOptions {
        timeout: Duration::from_secs(20),
        settle: Duration::from_secs(3),
        ..RenderOptions::default()
    }
}

/// A page whose content only exists after the actions run.
fn fixture() -> std::path::PathBuf {
    let dir = config().data_dir.join("fixtures");
    std::fs::create_dir_all(&dir).expect("fixtures dir");
    let path = dir.join("actions.html");
    std::fs::write(
        &path,
        r#"<!doctype html>
<html><head><title>actions</title></head>
<body>
  <button id="go" onclick="document.getElementById('out').textContent =
    'clicked:' + document.getElementById('q').value">go</button>
  <input id="q">
  <div id="out">untouched</div>
  <p>Enough prose to look like a page rather than a shell. It has a few sentences,
     which is what keeps a thin-content probe quiet.</p>
  <img alt="wide" src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" width="10" height="4000">
</body></html>"#,
    )
    .expect("write fixture");
    path
}

fn base64_decode(text: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .expect("valid base64")
}

#[tokio::test]
#[ignore = "needs a managed browser: FERRET_BROWSER_PATH or `ferret browser install`"]
async fn actions_run_in_order_and_a_screenshot_is_a_png() {
    let cfg = config();
    let Some(source) = BrowserManager::new(&cfg).resolve() else {
        eprintln!("no browser installed; skipping (run `ferret browser install`)");
        return;
    };
    let session = launch(&source).await.expect("launch");
    let path = fixture();
    let url = format!("file://{}", path.display());

    let actions = vec![
        BrowserAction::Type {
            selector: "#q".into(),
            text: "rust".into(),
        },
        BrowserAction::Click {
            selector: "#go".into(),
        },
        BrowserAction::WaitFor {
            selector: "#out".into(),
            timeout: Some(3_000),
        },
        BrowserAction::Wait { ms: 100 },
        BrowserAction::Scroll {
            direction: ScrollDirection::Down,
            amount: Some(200),
        },
        BrowserAction::Screenshot,
    ];

    let page = session
        .fetch_with_actions(&url, &short_options(), &actions, true)
        .await
        .expect("render with actions");

    let outcomes: Vec<(u32, &str, bool)> = page
        .action_results
        .iter()
        .map(|result| {
            (
                result.action_index,
                result.action_type.as_str(),
                result.success,
            )
        })
        .collect();
    assert_eq!(
        outcomes,
        vec![
            (0, "type", true),
            (1, "click", true),
            (2, "wait_for", true),
            (3, "wait", true),
            (4, "scroll", true),
            (5, "screenshot", true),
        ],
        "{:?}",
        page.action_results
    );

    // The click read the typed value, so the DOM changed in the order the actions ran.
    assert!(
        page.content.html.contains("clicked:rust"),
        "the page did not reflect the actions: {}",
        page.content.html
    );

    let action_shot = page
        .action_results
        .iter()
        .find(|result| result.action_type == "screenshot")
        .and_then(|result| result.screenshot.as_deref())
        .expect("the screenshot action returned one");
    let request_shot = page
        .screenshot
        .as_deref()
        .expect("the request asked for one");
    for encoded in [action_shot, request_shot] {
        let bytes = base64_decode(encoded);
        assert_eq!(
            &bytes[..8],
            b"\x89PNG\r\n\x1a\n",
            "a screenshot is a PNG, not an empty string"
        );
    }

    session.close().await;
}

#[tokio::test]
#[ignore = "needs a managed browser: FERRET_BROWSER_PATH or `ferret browser install`"]
async fn a_storage_state_session_reaches_the_origin_with_its_cookie() {
    let cfg = config();
    let Some(source) = BrowserManager::new(&cfg).resolve() else {
        eprintln!("no browser installed; skipping (run `ferret browser install`)");
        return;
    };

    // A one-shot origin that reports the Cookie header it received.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 8192];
            let read = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..read]);
            let cookie = request
                .lines()
                .find_map(|line| line.strip_prefix("Cookie: "))
                .unwrap_or("no-cookie")
                .trim()
                .to_string();
            let body = format!("<html><body><p>cookie={cookie}</p></body></html>");
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });

    let state = ferret_fetch::auth::AuthState {
        cookies: vec![ferret_fetch::auth::CookieSeed {
            name: "sid".into(),
            value: "abc123".into(),
            domain: Some("127.0.0.1".into()),
            path: Some("/".into()),
            expires: None,
            http_only: false,
            secure: false,
            same_site: None,
        }],
        origins: Vec::new(),
    };

    let session = launch(&source).await.expect("launch");
    let applied = session
        .apply_auth_state(&state)
        .await
        .expect("seed the session");
    assert_eq!(applied.cookies, 1);

    let page = session
        .fetch_html_with_options(&format!("http://{addr}/"), &short_options())
        .await
        .expect("navigate");
    assert!(
        page.html.contains("cookie=sid=abc123"),
        "the session cookie did not reach the origin: {}",
        page.html
    );

    session.close().await;
}

#[tokio::test]
#[ignore = "needs a managed browser: FERRET_BROWSER_PATH or `ferret browser install`"]
async fn a_stealth_session_does_not_advertise_automation() {
    let cfg = config();
    let Some(source) = BrowserManager::new(&cfg).resolve() else {
        eprintln!("no browser installed; skipping (run `ferret browser install`)");
        return;
    };
    let session = ferret_fetch::browser::session::launch_stealth(&source, "America/New_York", None)
        .await
        .expect("launch stealth");

    // The page reports the four properties a detector reads first, in its title, so the answer
    // comes back through the same HTML read the tool performs.
    let dir = cfg.data_dir.join("fixtures");
    std::fs::create_dir_all(&dir).expect("fixtures dir");
    let path = dir.join("stealth.html");
    std::fs::write(
        &path,
        r#"<!doctype html>
<html><head><title>pending</title></head>
<body>
  <p>Enough prose to look like a page rather than a shell. A few sentences,
     which is what keeps a thin-content probe quiet.</p>
  <script>
    document.title = JSON.stringify({
      webdriver: navigator.webdriver,
      webdriver_type: typeof navigator.webdriver,
      own: Object.getOwnPropertyNames(navigator),
      plugins: navigator.plugins ? navigator.plugins.length : 0,
      languages: navigator.languages,
      chrome: typeof window.chrome,
      platform: navigator.platform,
      ua: navigator.userAgent
    });
  </script>
</body></html>"#,
    )
    .expect("write fixture");

    let page = session
        .fetch_with_actions(
            &format!("file://{}", path.display()),
            &RenderOptions {
                stealth: true,
                ..short_options()
            },
            &[],
            false,
        )
        .await
        .expect("render");

    let title = page
        .content
        .html
        .split("<title>")
        .nth(1)
        .and_then(|rest| rest.split("</title>").next())
        .expect("the probe title");
    let json: serde_json::Value = serde_json::from_str(title).expect("json");
    // A browser that is not being driven reports `false`, and the descriptor lives on the
    // prototype: an own property on `navigator` is the tell this test exists for.
    assert_eq!(
        json["webdriver"],
        serde_json::json!(false),
        "navigator.webdriver must be false: {json}"
    );
    assert_eq!(json["webdriver_type"], "boolean", "{json}");
    assert_eq!(
        json["own"],
        serde_json::json!([]),
        "own properties on navigator are the tell: {json}"
    );
    // Recorded, not asserted: the count is the browser's own. This build no longer fabricates a
    // three-entry plugin array (which replaced the real one), so whatever the build reports is what
    // a detector sees.
    eprintln!("navigator.plugins.length = {}", json["plugins"]);
    assert!(json["plugins"].is_u64(), "{json}");
    assert_eq!(json["chrome"], "object", "{json}");
    assert!(
        !json["ua"].as_str().unwrap_or("").contains("HeadlessChrome"),
        "the UA still says HeadlessChrome: {json}"
    );
    assert_eq!(
        json["platform"],
        ferret_fetch::stealth::platform(),
        "the platform token disagrees with the host: {json}"
    );

    session.close().await;
}
