//! One browser session: launch, navigate, hand back the rendered HTML.
//!
//! Scoped to what the fetch ladder needs and nothing more. No tabs, no
//! interaction, no screenshots — a caller that wants those gets them in a later
//! change with its own spec.
//!
//! # Launch shape
//!
//! A **fresh temporary profile per session**. Inheriting a human's profile would
//! hand this process their cookies and their logged-in state, which is neither
//! safe nor what a fetch is asking for. The flags that keep Chromium quiet come
//! from the reference's launcher: no first run, no default-browser check, a mock
//! keychain, no component updates, no background networking.

use std::path::PathBuf;
use std::time::Duration;

use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::network::EventResponseReceived;
use futures_util::StreamExt;

use super::BrowserSource;

/// A live browser and the page handle the ladder uses.
pub struct BrowserSession {
    browser: Browser,
    /// Polls the CDP event stream. Without a driver the connection stalls, so this
    /// task is part of the session's contract, not an optimisation.
    _driver: tokio::task::JoinHandle<()>,
    /// Held for its `Drop`: the directory is removed with the session.
    _profile: TempProfile,
    /// Recorded at launch, for diagnostics and the parity harness.
    pub user_agent: Option<String>,
    /// Set by [`BrowserSession::close`] so `Drop` does not double-shut-down.
    closed: bool,
}

/// What a navigation produced.
#[derive(Debug, Clone)]
pub struct PageContent {
    pub final_url: String,
    pub html: String,
    pub status: Option<u16>,
}

impl BrowserSession {
    /// Navigate and return the rendered HTML.
    ///
    /// `settle_budget` is a **ceiling, not a wait**. Polling the document's text
    /// length and stopping when it stops changing is both faster than a fixed
    /// sleep on a static page and more reliable on a slow one: measured against
    /// Bing, 1.2 s of sleep produced only navigation chrome, and 6 s produced the
    /// results — a fixed constant would have to be the worst case for every page.
    pub async fn fetch_html(
        &self,
        url: &str,
        timeout: Duration,
        settle_budget: Duration,
    ) -> Result<PageContent, String> {
        let page = tokio::time::timeout(timeout, self.browser.new_page(url))
            .await
            .map_err(|_| {
                format!(
                    "browser did not open {url} within {}ms",
                    timeout.as_millis()
                )
            })?
            .map_err(|e| format!("browser could not open {url}: {e}"))?;

        let settled_ms = settle_until_stable(&page, settle_budget).await;
        tracing::debug!(url, settled_ms, "document settled");

        let html = tokio::time::timeout(timeout, page.content())
            .await
            .map_err(|_| format!("browser did not return content for {url}"))?
            .map_err(|e| format!("browser could not read content for {url}: {e}"))?;

        let final_url = page
            .url()
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| url.to_string());

        Ok(PageContent {
            final_url,
            html,
            // Status is not read: the ladder's job here is content, and a status
            // probe would need the navigation response wired through. A 404 body
            // renders, and empty extraction reports it honestly downstream.
            status: None,
        })
    }
}

impl BrowserSession {
    /// Shut the browser down deterministically.
    ///
    /// Worth the call: a session dropped without it leaves Chromium to be killed
    /// in the background, which prints a warning and, in a long-running process,
    /// means zombie children accumulate.
    pub async fn close(mut self) {
        self.closed = true;
        // Close BEFORE aborting the driver: `Browser::close` sends a CDP command and
        // waits for the handler to observe the reply. Aborting first leaves the
        // command unanswered, Chromium is then killed in the background, and the
        // caller sees a "not closed manually" warning for what was a clean shutdown.
        let _ = tokio::time::timeout(Duration::from_secs(5), self.browser.close()).await;
        // `close` only *requests* the shutdown; the spawned child is collected here
        // so it is not left as a zombie (the crate's own docs recommend this pair).
        let _ = tokio::time::timeout(Duration::from_secs(5), self.browser.wait()).await;
        self._driver.abort();
    }
}

impl Drop for BrowserSession {
    fn drop(&mut self) {
        // The driver task holds a clone of the handler; aborting it lets the
        // browser's own Drop close the socket. `close()` already did this.
        if !self.closed {
            self._driver.abort();
        }
    }
}

/// A profile directory that removes itself.
struct TempProfile(PathBuf);

impl Drop for TempProfile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Launch `source` headless and connect over CDP.
pub async fn launch(source: &BrowserSource) -> Result<BrowserSession, String> {
    let profile_dir = std::env::temp_dir().join(format!(
        "ferret-browser-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&profile_dir)
        .map_err(|e| format!("could not create browser profile dir: {e}"))?;
    let profile = TempProfile(profile_dir.clone());

    let mut builder = BrowserConfig::builder()
        .chrome_executable(source.executable())
        .user_data_dir(&profile_dir)
        .new_headless_mode()
        // `--remote-debugging-port=0` lets the kernel pick, so two sessions never
        // fight over a port. chromiumoxide reads the chosen port from the child's
        // stderr.
        .arg("--remote-debugging-port=0")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--use-mock-keychain")
        .arg("--password-store=basic")
        .arg("--disable-component-update")
        .arg("--disable-background-networking")
        .arg("--disable-gpu");

    // Running as root inside a container cannot use the sandbox. Detected rather
    // than configured, because a wrong answer here turns into a launch failure
    // with a message that does not mention sandboxing.
    #[cfg(unix)]
    if is_root() {
        builder = builder.arg("--no-sandbox");
    }

    for arg in source.extra_args() {
        builder = builder.arg(arg.as_str());
    }

    let config = builder
        .build()
        .map_err(|e| format!("invalid browser config: {e}"))?;

    let (browser, mut handler) = Browser::launch(config)
        .await
        .map_err(|e| format!("browser launch failed: {e}"))?;

    let driver = tokio::spawn(async move {
        while let Some(event) = handler.next().await {
            if event.is_err() {
                break;
            }
        }
    });

    // Ask the browser what it thinks it is. Recorded, not enforced: a measured fact
    // about this host's build is worth more than an assumption.
    let user_agent = probe_user_agent(&browser).await;

    Ok(BrowserSession {
        browser,
        _driver: driver,
        _profile: profile,
        user_agent,
        closed: false,
    })
}

/// Poll the document until its text stops growing, or the budget runs out.
///
/// Returns how long it waited, for the log. Two consecutive equal samples are
/// required so a page that pauses mid-render is not read early; a zero-length
/// document does not count as stable, because a shell that never renders is
/// exactly what the caller needs to hear about.
async fn settle_until_stable(page: &chromiumoxide::Page, budget: Duration) -> u64 {
    const INTERVAL: Duration = Duration::from_millis(250);
    const MIN_WAIT: Duration = Duration::from_millis(300);

    let started = std::time::Instant::now();
    tokio::time::sleep(MIN_WAIT).await;

    let mut last: Option<usize> = None;
    let mut stable_samples = 0u8;

    while started.elapsed() < budget {
        tokio::time::sleep(INTERVAL).await;
        let len = page
            .evaluate("document.body ? document.body.innerText.length : 0")
            .await
            .ok()
            .and_then(|v| v.into_value::<i64>().ok())
            .unwrap_or(0) as usize;

        match last {
            Some(prev) if prev == len && len > 0 => {
                stable_samples += 1;
                if stable_samples >= 2 {
                    break;
                }
            }
            _ => stable_samples = 0,
        }
        last = Some(len);
    }

    started.elapsed().as_millis() as u64
}

/// Read the browser's own user agent over CDP.
async fn probe_user_agent(browser: &Browser) -> Option<String> {
    let page = browser.new_page("about:blank").await.ok()?;
    let ua = page
        .evaluate("navigator.userAgent")
        .await
        .ok()?
        .into_value::<String>()
        .ok()?;
    let _ = page.close().await;
    Some(ua)
}

#[cfg(unix)]
fn is_root() -> bool {
    // Avoid a libc dependency for one check: `/proc/self/status` is the portable
    // answer on Linux; on other unixes fall back to the environment.
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(uid) = line
                .strip_prefix("Uid:")
                .and_then(|rest| rest.split_whitespace().next())
            {
                return uid == "0";
            }
        }
    }
    std::env::var("USER").map(|u| u == "root").unwrap_or(false)
}

/// A CDP response event, exposed for a later change that wants the status code.
///
/// Kept referenced so the import is not dead: wiring status through the
/// navigation is the first thing `m2` will want here.
#[allow(dead_code)]
fn _status_of(event: &EventResponseReceived) -> u16 {
    event.response.status as u16
}
