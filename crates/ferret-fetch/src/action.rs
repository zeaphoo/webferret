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
use chromiumoxide::cdp::browser_protocol::page::{
    CaptureScreenshotParams, GetLayoutMetricsParams, Viewport,
};
use ferret_core::types::fetch::{ActionResult, BrowserAction, ScrollDirection};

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

/// Run `actions` in order and report one outcome per action.
pub async fn execute(page: &Page, actions: &[BrowserAction]) -> Vec<ActionResult> {
    let mut results = Vec::with_capacity(actions.len());
    for (index, action) in actions.iter().enumerate() {
        let outcome = tokio::time::timeout(action_timeout(action), run(page, action))
            .await
            .unwrap_or_else(|_| {
                Err(format!(
                    "{} action exceeded its {}ms budget",
                    action.type_name(),
                    action_timeout(action).as_millis()
                ))
            });
        let (success, error, screenshot) = match outcome {
            Ok(maybe_screenshot) => (true, None, maybe_screenshot),
            Err(error) => (false, Some(error), None),
        };
        results.push(ActionResult {
            action_index: index as u32,
            action_type: action.type_name().to_string(),
            success,
            error,
            screenshot,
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

/// One action. `Ok(Some(base64))` only from a `screenshot`.
async fn run(page: &Page, action: &BrowserAction) -> Result<Option<String>, String> {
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
            Ok(None)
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
            Ok(None)
        }
        BrowserAction::Wait { ms } => {
            tokio::time::sleep(Duration::from_millis(clamp_wait(*ms))).await;
            Ok(None)
        }
        BrowserAction::WaitFor { selector, timeout } => {
            let budget =
                Duration::from_millis(timeout.map(clamp_wait).unwrap_or(DEFAULT_WAIT_FOR_MS));
            wait_for(page, selector, budget).await?;
            Ok(None)
        }
        BrowserAction::Scroll { direction, amount } => {
            let pixels = match amount {
                Some(amount) => *amount,
                None => viewport_height(page).await,
            };
            let delta = match direction {
                ScrollDirection::Down => i64::from(pixels),
                ScrollDirection::Up => -i64::from(pixels),
            };
            page.evaluate(format!("window.scrollBy(0, {delta})"))
                .await
                .map_err(|error| format!("scroll: {error}"))?;
            Ok(None)
        }
        BrowserAction::Screenshot => Ok(Some(capture(page).await?)),
    }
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
async fn viewport_height(page: &Page) -> u32 {
    page.evaluate("window.innerHeight")
        .await
        .ok()
        .and_then(|value| value.into_value::<u32>().ok())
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
