//! One browser session: launch, navigate, settle, hand back the rendered HTML, close.
//!
//! Scoped to what the fetch ladder needs and nothing more. `docs/spec/browser-session.md` is the written
//! form; this file follows it.
//!
//! Two things here are load-bearing rather than incidental: the profile is **temporary and
//! per-session** (inheriting a human's cookies is neither safe nor what a fetch asked for), and the
//! settle wait is **a ceiling with a stopping condition** rather than a fixed sleep.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use chromiumoxide::browser::{Browser, BrowserConfig};
use futures_util::StreamExt;

use super::BrowserSource;

/// Switches that keep Chromium quiet and self-contained.
const QUIET_FLAGS: &[&str] = &[
    // The kernel picks the port, so two sessions never fight over one; the crate reads the chosen
    // port from the child's stderr.
    "--remote-debugging-port=0",
    "--no-first-run",
    "--no-default-browser-check",
    "--use-mock-keychain",
    "--password-store=basic",
    "--disable-component-update",
    "--disable-background-networking",
    "--disable-gpu",
];

/// How long to wait for the first paint before polling.
const FIRST_PAINT: Duration = Duration::from_millis(300);
/// How often to sample the document's text length.
const SAMPLE_INTERVAL: Duration = Duration::from_millis(250);
/// Consecutive equal, non-zero samples that mean "settled". Two, so a page that pauses mid-render is
/// not read early.
const STABLE_SAMPLES: u8 = 2;
/// How long a clean shutdown may take, twice: once for the request, once for the child.
const SHUTDOWN_BUDGET: Duration = Duration::from_secs(5);
/// The expression the settle loop reads. Text length, not HTML length: markup arrives in bursts as
/// scripts run.
const TEXT_LENGTH_EXPRESSION: &str = "document.body ? document.body.innerText.length : 0";

/// A live browser and the profile it owns.
pub struct BrowserSession {
    browser: Browser,
    /// Polls the CDP event stream. Without a driver the connection stalls, so this task is part of
    /// the session's contract, not an optimisation.
    driver: tokio::task::JoinHandle<()>,
    /// Held for its `Drop`: the directory is removed with the session.
    _profile: TempProfile,
    /// Recorded at launch, for diagnostics and the snapshot tests.
    pub user_agent: Option<String>,
}

/// What a navigation produced.
#[derive(Debug, Clone)]
pub struct PageContent {
    pub final_url: String,
    pub html: String,
    /// Always `None` today: reading it needs the navigation response wired through, and a 404 body
    /// renders — the extractor reports that honestly downstream. The field exists so a later change
    /// can fill it without changing the shape.
    pub status: Option<u16>,
}

impl BrowserSession {
    /// Navigate and return the rendered HTML.
    ///
    /// `settle_budget` is a **ceiling, not a wait**: see [`settle_until_stable`].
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
            .map_err(|error| format!("browser could not open {url}: {error}"))?;

        let settled_ms = settle_until_stable(&page, settle_budget).await;
        tracing::debug!(url, settled_ms, "document settled");

        let html = tokio::time::timeout(timeout, page.content())
            .await
            .map_err(|_| format!("browser did not return content for {url}"))?
            .map_err(|error| format!("browser could not read content for {url}: {error}"))?;

        // Read after navigation, because the site may have redirected.
        let final_url = page
            .url()
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| url.to_string());

        // Closed explicitly: a session may outlive one page, and a page left open holds a renderer.
        let _ = page.close().await;

        Ok(PageContent {
            final_url,
            html,
            status: None,
        })
    }

    /// Shut the browser down deterministically.
    pub async fn close(mut self) {
        // Close BEFORE the driver is aborted: `Browser::close` sends a CDP command and waits for the
        // handler to observe the reply. Aborting first leaves the command unanswered, Chromium is
        // then killed in the background, and the caller sees a "not closed manually" warning for what
        // was a clean shutdown.
        let _ = tokio::time::timeout(SHUTDOWN_BUDGET, self.browser.close()).await;
        // `close` only *requests* the shutdown; the spawned child is collected here so it is not left
        // as a zombie.
        let _ = tokio::time::timeout(SHUTDOWN_BUDGET, self.browser.wait()).await;
        self.driver.abort();
    }
}

impl Drop for BrowserSession {
    fn drop(&mut self) {
        // Aborting a finished task is a no-op, so this is safe after a clean `close()`: the driver
        // holds a clone of the handler, and letting it go is what lets the browser's own `Drop` close
        // the socket.
        self.driver.abort();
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
    let profile_dir = unique_profile_dir();
    std::fs::create_dir_all(&profile_dir)
        .map_err(|error| format!("could not create browser profile dir: {error}"))?;
    // Bound before the launch so a failed launch removes the directory too.
    let profile = TempProfile(profile_dir.clone());

    let mut builder = BrowserConfig::builder()
        .chrome_executable(source.executable())
        .user_data_dir(&profile_dir)
        .new_headless_mode();
    for flag in QUIET_FLAGS {
        builder = builder.arg(*flag);
    }
    // Running as root inside a container cannot use the sandbox. Detected rather than configured,
    // because a wrong answer here becomes a launch failure whose message never mentions sandboxing.
    if running_as_root() {
        builder = builder.arg("--no-sandbox");
    }
    for extra in source.extra_args() {
        builder = builder.arg(extra.as_str());
    }

    let config = builder
        .build()
        .map_err(|error| format!("invalid browser config: {error}"))?;
    let (browser, mut handler) = Browser::launch(config)
        .await
        .map_err(|error| format!("browser launch failed: {error}"))?;

    let driver = tokio::spawn(async move {
        while let Some(event) = handler.next().await {
            if event.is_err() {
                break;
            }
        }
    });

    // Recorded, not enforced: a measured fact about this host's build is worth more than an
    // assumption about it.
    let user_agent = probe_user_agent(&browser).await;

    Ok(BrowserSession {
        browser,
        driver,
        _profile: profile,
        user_agent,
    })
}

/// A directory no other session in this process or another can be using.
fn unique_profile_dir() -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("ferret-browser-{}-{stamp}", std::process::id()))
}

/// Poll the document until its text stops growing, or the budget runs out.
///
/// Returns how long it waited, for the log. Two consecutive equal samples are required so a page that
/// pauses mid-render is not read early; a zero-length document does not count as stable, because a
/// shell that never renders is exactly what the caller needs to hear about.
async fn settle_until_stable(page: &chromiumoxide::Page, budget: Duration) -> u64 {
    let started = Instant::now();
    tokio::time::sleep(FIRST_PAINT).await;

    let mut last: Option<usize> = None;
    let mut stable: u8 = 0;
    while started.elapsed() < budget {
        tokio::time::sleep(SAMPLE_INTERVAL).await;
        let length = text_length(page).await;
        match last {
            Some(previous) if previous == length && length > 0 => {
                stable += 1;
                if stable >= STABLE_SAMPLES {
                    break;
                }
            }
            _ => stable = 0,
        }
        last = Some(length);
    }
    started.elapsed().as_millis() as u64
}

/// The document's rendered text length, or zero when it cannot be read.
async fn text_length(page: &chromiumoxide::Page) -> usize {
    page.evaluate(TEXT_LENGTH_EXPRESSION)
        .await
        .ok()
        .and_then(|value| value.into_value::<i64>().ok())
        .unwrap_or(0) as usize
}

/// Read the browser's own user agent over CDP.
async fn probe_user_agent(browser: &Browser) -> Option<String> {
    let page = browser.new_page("about:blank").await.ok()?;
    let user_agent = page
        .evaluate("navigator.userAgent")
        .await
        .ok()?
        .into_value::<String>()
        .ok()?;
    let _ = page.close().await;
    Some(user_agent)
}

/// Is this process root?
///
/// `/proc/self/status` is the portable answer on Linux; other unixes fall back to the environment. A
/// libc dependency for one check is not worth it.
fn running_as_root() -> bool {
    #[cfg(unix)]
    {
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
        std::env::var("USER")
            .map(|user| user == "root")
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_directory_is_unique_per_call() {
        let first = unique_profile_dir();
        let second = unique_profile_dir();
        assert_ne!(first, second, "two sessions must not share a profile");
        assert!(
            first
                .to_string_lossy()
                .contains(&std::process::id().to_string()),
            "{}",
            first.display()
        );
        assert!(first.starts_with(std::env::temp_dir()));
    }

    #[test]
    fn a_profile_removes_itself_when_dropped() {
        let dir = unique_profile_dir();
        std::fs::create_dir_all(&dir).unwrap();
        assert!(dir.exists());
        drop(TempProfile(dir.clone()));
        assert!(!dir.exists(), "the directory goes with the session");
    }

    #[test]
    fn the_quiet_flags_are_not_repeated() {
        let mut seen = std::collections::HashSet::new();
        for flag in QUIET_FLAGS {
            assert!(seen.insert(*flag), "{flag} appears twice");
        }
        assert!(
            QUIET_FLAGS.contains(&"--remote-debugging-port=0"),
            "a fixed port makes two sessions fight"
        );
    }

    #[test]
    fn the_sandbox_flag_is_not_unconditional() {
        // The switch is added from `running_as_root()`, never from the constant list.
        assert!(!QUIET_FLAGS.contains(&"--no-sandbox"));
    }
}
