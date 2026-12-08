//! Browser actions: click, type, wait, scroll, screenshot.
//!
//! The caller gets a page *after* a small script has run against it, which is the difference between
//! reading a search form and reading its results. `docs/spec/browser-actions.md` is the written form;
//! this module follows it.
//!
//! Three rules are deliberate:
//!
//! 1. **A failed action is recorded, not fatal.** The page may still be worth returning, and a
//!    selector that moved should not cost the caller the body. The failure is in
//!    `action_results[i].error`, in the browser's own words.
//! 2. **Every action has its own budget.** A `wait` cannot exceed ten seconds; a selector wait
//!    defaults to five; everything else is bounded by [`PER_ACTION_TIMEOUT`]. Without that, one
//!    action on a page that never settles would spend the whole fetch budget.
//! 3. **Waits are polls, not sleeps.** `click`, `type` and `wait_for` poll for the element, because a
//!    single `find_element` on a page still rendering is a race, not a selector.

use std::time::Duration;

use base64::Engine as _;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::browser::{
    SetDownloadBehaviorBehavior, SetDownloadBehaviorParams,
};
use chromiumoxide::cdp::browser_protocol::dom::{
    GetDocumentParams, QuerySelectorParams, SetFileInputFilesParams,
};
use chromiumoxide::cdp::browser_protocol::page::{
    CaptureScreenshotParams, GetLayoutMetricsParams, Viewport,
};
use ferret_core::types::fetch::{ActionResult, BrowserAction, DownloadedFile, ScrollDirection};

/// Ceiling for one action that talks to the page. A `wait` is exempt: it is already bounded by
/// [`MAX_WAIT_MS`], which is larger.
pub const PER_ACTION_TIMEOUT: Duration = Duration::from_secs(5);
/// How early a selector wait gives up inside a click or type, so the useful "no element" sentence
/// wins over the outer action timeout.
const SELECTOR_HEADROOM: Duration = Duration::from_millis(500);
/// Coarsest `wait` a caller may ask for.
const MAX_WAIT_MS: u64 = 10_000;
/// How long `wait_for` waits when the action names no timeout.
const DEFAULT_WAIT_FOR_MS: u64 = 5_000;
/// How often a selector is re-tried.
const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Viewport height assumed when the page will not report one (a headless page before layout).
const FALLBACK_VIEWPORT: u32 = 720;
/// How long a `download` action waits for the click to produce a complete file.
const DOWNLOAD_BUDGET: Duration = Duration::from_secs(10);
/// How often the download directory is checked.
const DOWNLOAD_POLL: Duration = Duration::from_millis(100);

/// Run `actions` in order and report one outcome per action.
pub async fn execute(
    page: &Page,
    world: &crate::browser::world::World,
    actions: &[BrowserAction],
) -> Vec<ActionResult> {
    let mut results = Vec::with_capacity(actions.len());
    for (index, action) in actions.iter().enumerate() {
        let outcome = tokio::time::timeout(action_timeout(action), run(page, world, action))
            .await
            .unwrap_or_else(|_| {
                Err(format!(
                    "{} action exceeded its {}ms budget",
                    action.type_name(),
                    action_timeout(action).as_millis()
                ))
            });
        let (success, error, screenshot, download) = match outcome {
            Ok(Capture::None) => (true, None, None, None),
            Ok(Capture::Screenshot(encoded)) => (true, None, Some(encoded), None),
            Ok(Capture::Download(file)) => (true, None, None, Some(file)),
            Err(error) => (false, Some(error), None, None),
        };
        results.push(ActionResult {
            action_index: index as u32,
            action_type: action.type_name().to_string(),
            success,
            error,
            screenshot,
            download,
        });
    }
    results
}

/// The budget one action gets.
pub fn action_timeout(action: &BrowserAction) -> Duration {
    match action {
        BrowserAction::Wait { ms } => Duration::from_millis(clamp_wait(*ms) + 1_000),
        BrowserAction::WaitFor { timeout, .. } => {
            Duration::from_millis(timeout.map(clamp_wait).unwrap_or(DEFAULT_WAIT_FOR_MS) + 1_000)
        }
        _ => PER_ACTION_TIMEOUT,
    }
}

/// `wait` values are clamped rather than refused: a caller asking for a minute is asking for "long
/// enough", and the cap is what keeps that request inside a fetch budget.
pub fn clamp_wait(ms: u64) -> u64 {
    ms.min(MAX_WAIT_MS)
}

/// What one action produced.
enum Capture {
    None,
    Screenshot(String),
    Download(DownloadedFile),
}

/// One action.
async fn run(
    page: &Page,
    world: &crate::browser::world::World,
    action: &BrowserAction,
) -> Result<Capture, String> {
    match action {
        BrowserAction::Click { selector } => {
            let element = wait_for(
                page,
                selector,
                PER_ACTION_TIMEOUT.saturating_sub(SELECTOR_HEADROOM),
            )
            .await?;
            element
                .click()
                .await
                .map_err(|error| format!("click {selector}: {error}"))?;
            Ok(Capture::None)
        }
        BrowserAction::Type { selector, text } => {
            let element = wait_for(
                page,
                selector,
                PER_ACTION_TIMEOUT.saturating_sub(SELECTOR_HEADROOM),
            )
            .await?;
            element
                .type_str(text)
                .await
                .map_err(|error| format!("type into {selector}: {error}"))?;
            Ok(Capture::None)
        }
        BrowserAction::Wait { ms } => {
            tokio::time::sleep(Duration::from_millis(clamp_wait(*ms))).await;
            Ok(Capture::None)
        }
        BrowserAction::WaitFor { selector, timeout } => {
            let budget =
                Duration::from_millis(timeout.map(clamp_wait).unwrap_or(DEFAULT_WAIT_FOR_MS));
            wait_for(page, selector, budget).await?;
            Ok(Capture::None)
        }
        BrowserAction::Scroll { direction, amount } => {
            let pixels = match amount {
                Some(amount) => *amount,
                None => viewport_height(page, world).await,
            };
            let delta = match direction {
                ScrollDirection::Down => i64::from(pixels),
                ScrollDirection::Up => -i64::from(pixels),
            };
            world
                .eval(page, format!("window.scrollBy(0, {delta})"))
                .await
                .map_err(|error| format!("scroll: {error}"))?;
            Ok(Capture::None)
        }
        BrowserAction::Screenshot => Ok(Capture::Screenshot(capture(page).await?)),
        BrowserAction::Upload { selector, files } => {
            upload(page, selector, files).await?;
            Ok(Capture::None)
        }
        BrowserAction::Drag { from, to } => {
            drag(page, world, from, to).await?;
            Ok(Capture::None)
        }
        BrowserAction::Download { selector } => {
            Ok(Capture::Download(download(page, selector).await?))
        }
    }
}

/// Set a file input's files through the DOM domain.
///
/// Paths are resolved here, before the browser sees them: a missing path becomes this action's error
/// rather than a browser error about a path the caller cannot see.
async fn upload(page: &Page, selector: &str, files: &[String]) -> Result<(), String> {
    if files.is_empty() {
        return Err("upload needs at least one file".to_string());
    }
    for file in files {
        if !std::path::Path::new(file).is_file() {
            return Err(format!("upload file not found: {file}"));
        }
    }
    let document = page
        .execute(GetDocumentParams::default())
        .await
        .map_err(|error| format!("upload: could not read the document: {error}"))?;
    let found = page
        .execute(QuerySelectorParams::new(document.root.node_id, selector))
        .await
        .map_err(|error| format!("upload: could not query {selector}: {error}"))?;
    if *found.node_id.inner() == 0 {
        return Err(format!("no element for {selector}"));
    }
    let mut params = SetFileInputFilesParams::new(files.to_vec());
    params.node_id = Some(found.node_id);
    page.execute(params)
        .await
        .map_err(|error| format!("upload into {selector}: {error}"))?;
    Ok(())
}

/// Dispatch an HTML5 drag from one element to another.
///
/// Synthesised DragEvents, not a mouse trajectory: a page that listens for `dragstart`/`drop` sees
/// the same sequence, while a canvas widget driven by pointer coordinates does not. The limitation is
/// stated in the spec rather than hidden.
async fn drag(
    page: &Page,
    world: &crate::browser::world::World,
    from: &str,
    to: &str,
) -> Result<(), String> {
    let from = serde_json::to_string(from).map_err(|error| error.to_string())?;
    let to = serde_json::to_string(to).map_err(|error| error.to_string())?;
    let script = format!(
        r#"(() => {{
  const source = document.querySelector({from});
  const target = document.querySelector({to});
  if (!source || !target) return 'missing';
  const data = new DataTransfer();
  const fire = (element, type) => element.dispatchEvent(
    new DragEvent(type, {{ bubbles: true, cancelable: true, dataTransfer: data }})
  );
  fire(source, 'dragstart');
  fire(target, 'dragenter');
  fire(target, 'dragover');
  fire(target, 'drop');
  fire(source, 'dragend');
  return 'ok';
}})()"#
    );
    let value = world
        .value::<String>(page, script)
        .await
        .map_err(|error| format!("drag: {error}"))?;
    if value == "ok" {
        Ok(())
    } else {
        Err(format!("drag: no element for {from} or {to}"))
    }
}

/// Click a selector and return the file the click downloaded.
async fn download(page: &Page, selector: &str) -> Result<DownloadedFile, String> {
    let dir = std::env::temp_dir().join(format!(
        "ferret-download-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("download: could not create {}: {error}", dir.display()))?;
    let outcome = download_into(page, selector, &dir).await;
    // The directory is this action's alone, so removing it cannot touch a caller's files.
    let _ = std::fs::remove_dir_all(&dir);
    outcome
}

async fn download_into(
    page: &Page,
    selector: &str,
    dir: &std::path::Path,
) -> Result<DownloadedFile, String> {
    let mut params = SetDownloadBehaviorParams::new(SetDownloadBehaviorBehavior::Allow);
    params.download_path = Some(dir.display().to_string());
    params.events_enabled = Some(true);
    page.execute(params)
        .await
        .map_err(|error| format!("download: could not allow downloads: {error}"))?;

    let result = async {
        let element = wait_for(
            page,
            selector,
            PER_ACTION_TIMEOUT.saturating_sub(SELECTOR_HEADROOM),
        )
        .await?;
        element
            .click()
            .await
            .map_err(|error| format!("download: click {selector}: {error}"))?;

        let started = std::time::Instant::now();
        loop {
            if let Some(path) = completed_download(dir) {
                let bytes = std::fs::read(&path)
                    .map_err(|error| format!("download: could not read the file: {error}"))?;
                if bytes.is_empty() {
                    // A zero-byte file is still being written; give it another round.
                    tokio::time::sleep(DOWNLOAD_POLL).await;
                    continue;
                }
                let filename = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                return Ok(DownloadedFile {
                    filename,
                    bytes: bytes.len() as u64,
                    base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
                });
            }
            if started.elapsed() >= DOWNLOAD_BUDGET {
                return Err(format!(
                    "no download appeared within {}ms after clicking {selector}",
                    DOWNLOAD_BUDGET.as_millis()
                ));
            }
            tokio::time::sleep(DOWNLOAD_POLL).await;
        }
    }
    .await;

    // Leave the browser denying downloads again: the next render in a pooled session should not
    // silently accept one just because a previous action allowed it.
    let _ = page
        .execute(SetDownloadBehaviorParams::new(
            SetDownloadBehaviorBehavior::Deny,
        ))
        .await;
    result
}

/// The newest complete file in `dir`, ignoring Chrome's in-progress `.crdownload` sidecars.
fn completed_download(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut best: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path.file_name()?.to_string_lossy().into_owned();
        if name.ends_with(".crdownload") || name.ends_with(".tmp") || name.starts_with('.') {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.len() == 0 {
            continue;
        }
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        if best.as_ref().is_none_or(|(seen, _)| modified > *seen) {
            best = Some((modified, path));
        }
    }
    best.map(|(_, path)| path)
}

/// Capture the whole document as a base64 PNG.
///
/// Chrome has no `fullPage` switch: the scrollable size is read first and used as the clip. A page
/// too large for the compositor is a browser error, and is reported as one rather than silently
/// cropped to the viewport — a caller that asked for the page and got the top 720 pixels would have
/// no way to tell.
pub(crate) async fn capture(page: &Page) -> Result<String, String> {
    let metrics = page
        .execute(GetLayoutMetricsParams::default())
        .await
        .map_err(|error| format!("screenshot: could not read the page size: {error}"))?;
    let size = metrics.css_content_size.clone();
    let clip = Viewport {
        x: 0.0,
        y: 0.0,
        width: size.width.max(1.0),
        height: size.height.max(1.0),
        scale: 1.0,
    };
    let params = CaptureScreenshotParams::builder()
        .capture_beyond_viewport(true)
        .clip(clip)
        .build();
    let bytes = page
        .screenshot(params)
        .await
        .map_err(|error| format!("screenshot: {error}"))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// Poll for a selector until it appears or the budget runs out.
async fn wait_for(
    page: &Page,
    selector: &str,
    budget: Duration,
) -> Result<chromiumoxide::element::Element, String> {
    let started = std::time::Instant::now();
    loop {
        match page.find_element(selector).await {
            Ok(element) => return Ok(element),
            Err(error) => {
                if started.elapsed() >= budget {
                    return Err(format!(
                        "no element for {selector} within {}ms: {error}",
                        budget.as_millis()
                    ));
                }
                tokio::time::sleep(POLL_INTERVAL).await;
            }
        }
    }
}

/// The window's inner height, or the fallback when the page will not report one.
async fn viewport_height(page: &Page, world: &crate::browser::world::World) -> u32 {
    world
        .eval(page, "window.innerHeight")
        .await
        .ok()
        .and_then(|value| value.as_u64())
        .map(|height| height as u32)
        .unwrap_or(FALLBACK_VIEWPORT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_is_clamped_rather_than_refused() {
        assert_eq!(clamp_wait(500), 500);
        assert_eq!(clamp_wait(60_000), MAX_WAIT_MS);
    }

    /// A `wait` budget must exceed the sleep it bounds, or the timer fires before the action ends.
    #[test]
    fn the_wait_budget_covers_the_sleep() {
        let action = BrowserAction::Wait { ms: 9_000 };
        assert!(action_timeout(&action) > Duration::from_millis(9_000));
        // Even a 10 s wait, the cap, keeps its own headroom.
        assert!(
            action_timeout(&BrowserAction::Wait { ms: u64::MAX })
                > Duration::from_millis(MAX_WAIT_MS)
        );
    }

    #[test]
    fn a_selector_wait_uses_the_default_when_unset() {
        let with = BrowserAction::WaitFor {
            selector: "#a".into(),
            timeout: Some(1_000),
        };
        assert_eq!(action_timeout(&with), Duration::from_millis(2_000));
        let without = BrowserAction::WaitFor {
            selector: "#a".into(),
            timeout: None,
        };
        assert_eq!(
            action_timeout(&without),
            Duration::from_millis(DEFAULT_WAIT_FOR_MS + 1_000)
        );
    }

    #[test]
    fn every_action_reports_its_wire_name() {
        assert_eq!(
            BrowserAction::Click {
                selector: "a".into()
            }
            .type_name(),
            "click"
        );
        assert_eq!(
            BrowserAction::WaitFor {
                selector: "a".into(),
                timeout: None
            }
            .type_name(),
            "wait_for"
        );
        assert_eq!(BrowserAction::Screenshot.type_name(), "screenshot");
        assert_eq!(
            BrowserAction::Upload {
                selector: "input".into(),
                files: vec!["/tmp/a".into()]
            }
            .type_name(),
            "upload"
        );
        assert_eq!(
            BrowserAction::Drag {
                from: "#a".into(),
                to: "#b".into()
            }
            .type_name(),
            "drag"
        );
        assert_eq!(
            BrowserAction::Download {
                selector: "a".into()
            }
            .type_name(),
            "download"
        );
    }

    /// The three transfer actions deserialize from the same tagged shape as the rest.
    #[test]
    fn transfer_actions_deserialize_from_the_wire_shape() {
        let actions: Vec<BrowserAction> = serde_json::from_str(
            r##"[
                {"type":"upload","selector":"#file","files":["/tmp/a.txt"]},
                {"type":"drag","from":"#src","to":"#dst"},
                {"type":"download","selector":"#dl"}
            ]"##,
        )
        .expect("parse");
        assert_eq!(actions.len(), 3);
        assert_eq!(actions[0].type_name(), "upload");
        assert_eq!(actions[2].type_name(), "download");
    }

    /// The wire shape is the reference's: a tagged object, `snake_case` variants, `scroll`
    /// direction defaulting to down.
    #[test]
    fn actions_deserialize_from_the_wire_shape() {
        let actions: Vec<BrowserAction> = serde_json::from_str(
            r##"[
                {"type":"click","selector":"#go"},
                {"type":"type","selector":"#q","text":"rust"},
                {"type":"wait","ms":10},
                {"type":"wait_for","selector":".row"},
                {"type":"scroll"},
                {"type":"screenshot"}
            ]"##,
        )
        .expect("parse");
        assert_eq!(actions.len(), 6);
        assert_eq!(
            actions[4],
            BrowserAction::Scroll {
                direction: ScrollDirection::Down,
                amount: None
            }
        );
    }

    /// An unknown action type is refused at parse time, naming the variant. A caller with a typo
    /// gets one clear error instead of a per-action mystery.
    #[test]
    fn an_unknown_action_type_is_refused() {
        let error =
            serde_json::from_str::<Vec<BrowserAction>>(r#"[{"type":"hover","selector":"a"}]"#)
                .unwrap_err()
                .to_string();
        assert!(error.contains("hover"), "{error}");
    }
}
