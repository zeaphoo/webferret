//! What a page can see from inside a hardened session.
//!
//! `testdata/stealth/detect/probes.html` runs the probes a detector runs — the automation flag, its
//! descriptor and its getter, the UA/client-hint pair, `screen` against the viewport, focus, the
//! surfaces this build does not fabricate, and the console trap that a CDP client trips — and writes
//! its findings as base64 into `#report`. This test asserts the ones that are contract and prints
//! the rest, so a change in a browser build is visible rather than silent.
//!
//! Ignored by default because it launches a real browser:
//!
//! ```text
//! cargo test -p ferret-fetch --test stealth_probes -- --ignored --nocapture
//! ```

use std::time::Duration;

use base64::Engine as _;
use ferret_config::Config;
use ferret_fetch::browser::BrowserManager;
use ferret_fetch::browser::session::{RenderOptions, launch_stealth};
use serde_json::Value;

fn fixture() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/stealth/detect/probes.html");
    format!("file://{}", path.display())
}

fn options() -> RenderOptions {
    RenderOptions {
        timeout: Duration::from_secs(30),
        settle: Duration::from_secs(2),
        stealth: true,
        ..RenderOptions::default()
    }
}

fn report(html: &str) -> Value {
    let start = html
        .find("id=\"report\">")
        .expect("the report element is present")
        + "id=\"report\">".len();
    let end = html[start..].find("</pre>").expect("the report is closed") + start;
    let encoded = html[start..end].trim();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .expect("the report is base64");
    serde_json::from_slice(&bytes).expect("the report is JSON")
}

#[tokio::test]
#[ignore = "needs a managed browser: FERRET_BROWSER_PATH or `ferret browser install`"]
async fn a_hardened_session_presents_a_coherent_fingerprint() {
    let config = Config {
        data_dir: std::env::temp_dir()
            .join(format!("ferret-stealth-probes-{}", std::process::id())),
        ..Config::default()
    };
    let Some(source) = BrowserManager::new(&config).resolve() else {
        eprintln!("no browser installed; skipping (run `ferret browser install`)");
        return;
    };
    let session = launch_stealth(&source, "America/New_York", None)
        .await
        .expect("launch the hardened session");
    let page = session
        .fetch_html_with_options(&fixture(), &options())
        .await
        .expect("render the probe page");
    session.close().await;

    let report = report(&page.html);
    eprintln!(
        "stealth probes: {}",
        serde_json::to_string_pretty(&report).unwrap()
    );

    // 1. The automation flag, the way a detector asks for it.
    assert_eq!(
        report["webdriver"],
        Value::Bool(false),
        "navigator.webdriver must be false, not undefined or true: {report}"
    );
    assert_eq!(
        report["webdriver_on_prototype"],
        Value::Bool(true),
        "the descriptor must live on Navigator.prototype: {report}"
    );
    assert_eq!(
        report["webdriver_getter_native"],
        Value::Bool(true),
        "a patched getter that stringifies as source is a tell: {report}"
    );
    assert_eq!(
        report["navigator_own_properties"],
        serde_json::json!([]),
        "own properties on navigator are the tell this build used to have: {report}"
    );

    // 2. The UA and its client hints are one value.
    let ua_major = report["ua_major"]
        .as_str()
        .expect("a Chrome version in the UA");
    let brands = report["ua_ch_brands"]
        .as_array()
        .expect("client hint brands");
    assert!(
        brands.iter().any(|brand| brand
            .as_str()
            .is_some_and(|b| b.ends_with(&format!("={ua_major}")))),
        "a brand must carry the UA's major version ({ua_major}): {report}"
    );
    let full = report["ua_ch_full"].as_array().expect("full version list");
    // Each entry is `Brand=<version>`; the version's major must be the UA's.
    assert!(
        full.iter().any(|brand| brand.as_str().is_some_and(|entry| {
            entry
                .split_once('=')
                .is_some_and(|(_, version)| version.split('.').next() == Some(ua_major))
        })),
        "the full version list must agree with the UA: {report}"
    );
    assert_eq!(
        report["ua_ch_architecture"].as_str(),
        Some("x86"),
        "Chrome on x86-64 reports x86 / bitness 64: {report}"
    );
    assert_eq!(report["ua_ch_bitness"].as_str(), Some("64"));

    // 3. Layout coherence.
    assert_eq!(
        report["has_focus"],
        Value::Bool(true),
        "a background page reports hasFocus() === false: {report}"
    );
    assert_eq!(
        report["screen"], report["viewport"],
        "screen and viewport must be the same size: {report}"
    );
    assert_eq!(report["screen"], serde_json::json!([1280, 800]));

    // 4. No main-world read. The probe page hooks `XMLSerializer.prototype.serializeToString`, so a
    //    driver that serialises the document from the page's own realm writes a marker into the very
    //    HTML it returns. The isolated world has its own prototype, so the hook never runs.
    assert!(
        // The serialised element, not the hook's source: the page carries the script either way.
        !page.html.contains("<meta name=\"ferret-main-world-read\""),
        "the document was serialised in the page's realm: {}",
        page.html
    );

    // 5. No CDP client was listening while the page's script ran: the console trap is silent.
    assert_eq!(
        report["console_trap_fired"],
        Value::Bool(false),
        "a console getter fired, so a CDP client serialised page arguments: {report}"
    );

    // 6. `chrome.runtime` is real, because a real (inert) extension is loaded: the object exists,
    //    its methods exist, and `id` is absent — which is what Chrome gives a page that an extension
    //    lists in `externally_connectable`. Fabricating the object gave `{}` with neither.
    assert_eq!(
        report["chrome_runtime"],
        Value::Bool(true),
        "the session extension did not load: {report}"
    );
    assert_eq!(
        report["chrome_runtime_methods"],
        Value::Bool(true),
        "chrome.runtime exists but is not the real object: {report}"
    );
    assert_eq!(
        report["chrome_runtime_id"],
        Value::Null,
        "a web page does not get the extension id: {report}"
    );

    // 7. Recorded, not asserted: these are the browser's own answers, which this build does not
    //    fabricate (a fake plugin array is more detectable than the absence it replaces).
    for key in ["plugins_length", "mime_types_length"] {
        eprintln!("baseline {key} = {}", report[key]);
    }
}
