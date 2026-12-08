//! One browser session: launch, navigate, settle, hand back the rendered HTML, close.
//!
//! Scoped to what the fetch ladder needs and nothing more. `docs/spec/browser-session.md` is the written
//! form; this file follows it.
//!
//! Two things here are load-bearing rather than incidental: the profile is **temporary and
//! per-session** (inheriting a human's cookies is neither safe nor what a fetch asked for), and the
//! settle wait is **a ceiling with a stopping condition** rather than a fixed sleep.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chromiumoxide::Page;
use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::browser::{
    SetDownloadBehaviorBehavior, SetDownloadBehaviorParams,
};
use chromiumoxide::cdp::browser_protocol::network::{
    EnableParams as NetworkEnable, EventResponseReceived, ResourceType,
};
use ferret_core::types::fetch::{ActionResult, BrowserAction};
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

/// The operational switches the driver would have passed, minus the one that advertises automation.
///
/// `chromiumoxide` launches with `--enable-automation` in its default set: it sets
/// `navigator.webdriver`, shows the "controlled by automated software" infobar and turns on
/// automation-only behaviour. The only way to remove one switch from that set is to drop the set
/// (`disable_default_args`) and name the rest here — so this list is the driver's defaults minus
/// `--enable-automation`, minus what [`QUIET_FLAGS`] already carries.
///
/// Every entry is about a headless browser behaving predictably (no first-run UI, no background
/// networking, no `/dev/shm` exhaustion, a stable colour profile), not about what a page sees. The
/// one entry that *is* page-visible is the language: `en-US` is what the UA and `navigator.languages`
/// claim, so the command line agrees with them instead of saying `en_US`.
pub const BASE_FLAGS: &[&str] = &[
    "--enable-features=NetworkService,NetworkServiceInProcess",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-breakpad",
    "--disable-client-side-phishing-detection",
    "--disable-component-extensions-with-background-pages",
    "--disable-default-apps",
    "--disable-dev-shm-usage",
    "--disable-features=TranslateUI",
    "--disable-hang-monitor",
    "--disable-ipc-flooding-protection",
    "--disable-popup-blocking",
    "--disable-prompt-on-repost",
    "--disable-renderer-backgrounding",
    "--disable-sync",
    "--force-color-profile=srgb",
    "--metrics-recording-only",
    "--enable-blink-features=IdleDetection",
    "--lang=en-US",
];

/// The switches one launch passes, in order: baseline, quiet, then stealth.
///
/// A function rather than three loops inside the launch, so a test can assert on the exact list —
/// "the automation flag is gone" is a property of the command line, and the command line is not
/// otherwise reachable from a test.
pub fn launch_flags(stealth: bool) -> Vec<&'static str> {
    let mut flags: Vec<&'static str> = BASE_FLAGS.to_vec();
    for flag in QUIET_FLAGS {
        // `--disable-gpu` is right for a render and wrong for a hardened one: it forces the software
        // rasterizer that stealth exists to avoid.
        if stealth && *flag == "--disable-gpu" {
            continue;
        }
        flags.push(flag);
    }
    if stealth {
        flags.extend(crate::stealth::LAUNCH_ARGS.iter().copied());
        // `--window-size` is a formatted value; the launch adds it separately.
    }
    flags
}

/// How long to wait for the first paint before polling.
const FIRST_PAINT: Duration = Duration::from_millis(300);
/// How often to sample the document's text length.
const SAMPLE_INTERVAL: Duration = Duration::from_millis(250);
/// Consecutive equal, non-zero samples that mean "settled". Two, so a page that pauses mid-render is
/// not read early.
const STABLE_SAMPLES: u8 = 2;
/// How long a clean shutdown may take, twice: once for the request, once for the child.
const SHUTDOWN_BUDGET: Duration = Duration::from_secs(5);
/// How long to let the DOM settle again after a caller's actions ran. A click can replace the whole
/// document; a bounded wait catches the common case without doubling the render budget.
const POST_ACTION_SETTLE: Duration = Duration::from_millis(2_000);
/// Budget for the throwaway page that installs an auth state before the real navigation.
const AUTH_PAGE_BUDGET: Duration = Duration::from_secs(10);
/// The expression the settle loop reads. Text length, not HTML length: markup arrives in bursts as
/// scripts run.
const TEXT_LENGTH_EXPRESSION: &str = "document.body ? document.body.innerText.length : 0";

/// How long to poll for the main document's response after a navigation.
const MAIN_RESPONSE_BUDGET: Duration = Duration::from_secs(2);
/// Read the document's doctype as its three DOM parts.
const DOCTYPE_EXPRESSION: &str = r#"() => {
    const d = document.doctype;
    return d ? JSON.stringify([d.name, d.publicId, d.systemId]) : "";
}"#;

/// Scroll to trigger lazy content, then return to the top. The step budget is the Rust-side timeout;
/// the JS also stops after a run of no-progress ticks.
const AUTO_SCROLL_EXPRESSION: &str = r#"() => new Promise((resolve) => {
    const target = document.scrollingElement || document.documentElement;
    if (!target) { resolve(0); return; }
    const step = Math.max(200, Math.round(target.clientHeight * 0.8));
    let ticks = 0, stalls = 0, lastTop = -1, lastHeight = -1;
    const timer = setInterval(() => {
        const top = target.scrollTop, height = target.scrollHeight;
        if (top === lastTop && height === lastHeight) { stalls++; } else { stalls = 0; }
        lastTop = top; lastHeight = height;
        ticks++;
        if (stalls >= 5 || ticks > 200) {
            clearInterval(timer);
            target.scrollTop = 0;
            resolve(ticks);
            return;
        }
        target.scrollTop = top + step;
    }, 100);
})"#;

/// A live browser and the profile it owns.
pub struct BrowserSession {
    browser: Browser,
    /// Polls the CDP event stream. Without a driver the connection stalls, so this task is part of
    /// the session's contract, not an optimisation.
    driver: tokio::task::JoinHandle<()>,
    /// Held for its `Drop`: the directory is removed with the session. Attaching to an existing
    /// browser owns no profile.
    _profile: Option<TempProfile>,
    /// The inert extension a hardened session loads, held for the same reason: the browser reads it
    /// from disk for as long as it runs.
    _extension: Option<TempProfile>,
    /// Recorded at launch, for diagnostics and the snapshot tests.
    pub user_agent: Option<String>,
    /// Pages kept for reuse. A page is navigated to `about:blank` before it returns to the pool.
    pages: Mutex<Vec<Page>>,
    /// How many pages the session keeps after a render.
    page_pool_limit: usize,
    /// The timezone a stealth page claims. Chosen at launch because it is a property of the
    /// session's identity, not of one render.
    stealth_timezone: String,
}

/// How many pages a session keeps for reuse by default.
pub const PAGE_POOL_LIMIT: usize = 8;

/// Options for one navigation.
#[derive(Debug, Clone)]
pub struct RenderOptions {
    /// Ceiling for opening the page, navigating and reading content.
    pub timeout: Duration,
    /// Ceiling on the settle wait, not a fixed sleep.
    pub settle: Duration,
    /// Scroll the page once to trigger lazy content before reading the DOM.
    pub scroll: bool,
    /// Whether Chrome may save a download. A clone denies this.
    pub allow_downloads: bool,
    /// Apply the stealth fingerprint before navigating. A property of the request: the same session
    /// can serve a plain render and a hardened one.
    pub stealth: bool,
    /// CSS injected into the live page before the snapshot. The clone uses this to hide known
    /// consent overlays while their JavaScript can still re-create them.
    pub overlay_css: Option<String>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            settle: Duration::from_secs(8),
            scroll: false,
            allow_downloads: true,
            stealth: false,
            overlay_css: None,
        }
    }
}

/// What a navigation with actions produced.
#[derive(Debug, Clone)]
pub struct RenderedPage {
    pub content: PageContent,
    /// Empty when the request carried no actions.
    pub action_results: Vec<ActionResult>,
    /// Present only when the request asked for a full-page screenshot.
    pub screenshot: Option<String>,
}

/// What a navigation produced.
#[derive(Debug, Clone)]
pub struct PageContent {
    /// The URL after redirects.
    pub final_url: String,
    /// The rendered HTML, including a restored doctype when the document had one.
    pub html: String,
    /// The main document's HTTP status when the network event supplied it.
    pub status: Option<u16>,
    /// The main document's MIME type when the network event supplied it.
    pub content_type: Option<String>,
}

/// Why a navigation failed.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    /// The main document is a file, not an HTML page.
    #[error("not HTML ({content_type}): {url}")]
    NotHtml {
        /// The URL that was navigated.
        url: String,
        /// The response's content type.
        content_type: String,
    },
    /// The page could not be opened, navigated or read.
    #[error("{0}")]
    Failed(String),
}

#[derive(Debug, Clone)]
struct MainResponse {
    mime_type: String,
    status: u16,
}

impl BrowserSession {
    /// Navigate and return the rendered HTML with the historical defaults.
    pub async fn fetch_html(
        &self,
        url: &str,
        timeout: Duration,
        settle_budget: Duration,
    ) -> Result<PageContent, RenderError> {
        self.fetch_html_with_options(
            url,
            &RenderOptions {
                timeout,
                settle: settle_budget,
                ..RenderOptions::default()
            },
        )
        .await
    }

    /// Navigate with explicit options and return the rendered HTML.
    pub async fn fetch_html_with_options(
        &self,
        url: &str,
        options: &RenderOptions,
    ) -> Result<PageContent, RenderError> {
        Ok(self.render(url, options, &[], false).await?.content)
    }

    /// Navigate, run the caller's actions, and return the body, the per-action outcomes and an
    /// optional full-page screenshot.
    pub async fn fetch_with_actions(
        &self,
        url: &str,
        options: &RenderOptions,
        actions: &[BrowserAction],
        screenshot: bool,
    ) -> Result<RenderedPage, RenderError> {
        self.render(url, options, actions, screenshot).await
    }

    /// Claim `timezone` for this session's stealth pages. Used when the session was attached to an
    /// existing browser, where launch flags cannot be supplied but per-page overrides still can.
    #[must_use]
    pub fn with_stealth_timezone(mut self, timezone: &str) -> Self {
        self.stealth_timezone = timezone.to_string();
        self
    }

    /// Read the live session back to a storage-state file.
    ///
    /// `origins` are the origins to read local storage for; CDP cannot enumerate origins, and the
    /// file's own list is the only honest source for them.
    pub async fn snapshot_auth_state(
        &self,
        origins: &[String],
        path: &std::path::Path,
    ) -> Result<(), String> {
        let page = self
            .acquire_page(AUTH_PAGE_BUDGET, "about:blank")
            .await
            .map_err(|error| format!("could not open a page to read the auth state: {error}"))?;
        let state = crate::auth::snapshot(&page, origins).await;
        self.release_page(page).await;
        let state = state?;
        crate::auth::write_state(path, &state)
    }

    /// Install a storage state into this session's browser context.
    ///
    /// A throwaway page carries the CDP commands: cookies and DOM storage belong to the context, so
    /// the page that installs them is not the page that navigates.
    pub async fn apply_auth_state(
        &self,
        state: &crate::auth::AuthState,
    ) -> Result<crate::auth::AuthApplied, String> {
        if state.is_empty() {
            return Ok(crate::auth::AuthApplied::default());
        }
        let page = self
            .acquire_page(AUTH_PAGE_BUDGET, "about:blank")
            .await
            .map_err(|error| format!("could not open a page to install the auth state: {error}"))?;
        let applied = crate::auth::apply(&page, state).await;
        self.release_page(page).await;
        applied
    }

    async fn render(
        &self,
        url: &str,
        options: &RenderOptions,
        actions: &[BrowserAction],
        screenshot: bool,
    ) -> Result<RenderedPage, RenderError> {
        let page = self.acquire_page(options.timeout, url).await?;

        // Before the first request: a UA override applied after navigation would change only the
        // next one, and an init script has to be registered before the document that runs it.
        if options.stealth {
            crate::stealth::apply(&page, self.user_agent.as_deref(), &self.stealth_timezone)
                .await
                .map_err(RenderError::Failed)?;
        }

        if !options.allow_downloads {
            // Best effort: the non-HTML detection still keeps a binary out of the mirror when the
            // protocol call is unsupported.
            let _ = self
                .browser
                .execute(SetDownloadBehaviorParams::new(
                    SetDownloadBehaviorBehavior::Deny,
                ))
                .await;
        }

        // The driver's reads move into an isolated world, and the Runtime domain is switched off
        // before the document's own scripts run. Both are the CDP-hygiene layer: `Runtime.enable`
        // and main-world evaluation are the two things a page can notice about a driver.
        crate::browser::world::disable_runtime(&page).await;

        let (main_response, mut watcher) = watch_main_document(&page).await;

        let navigation = tokio::time::timeout(options.timeout, page.goto(url)).await;
        let navigation = match navigation {
            Err(_) => Err(RenderError::Failed(format!(
                "browser did not navigate to {url} within {}ms",
                options.timeout.as_millis()
            ))),
            Ok(Err(error)) => Err(RenderError::Failed(format!("navigate {url}: {error}"))),
            Ok(Ok(_)) => Ok(()),
        };

        if let Some(main) = wait_for_main_response(&main_response).await
            && !is_html(&main.mime_type)
        {
            self.release_page(page).await;
            if let Some(watcher) = watcher.take() {
                watcher.abort();
            }
            return Err(RenderError::NotHtml {
                url: url.to_string(),
                content_type: main.mime_type,
            });
        }
        if let Err(error) = navigation {
            self.release_page(page).await;
            if let Some(watcher) = watcher.take() {
                watcher.abort();
            }
            return Err(error);
        }

        // The document exists now, so the world can be opened: a context belongs to a document, and
        // a navigation destroys every one of them.
        let world = crate::browser::world::World::open(&page)
            .await
            .map_err(RenderError::Failed)?;

        if let Some(css) = options.overlay_css.as_deref() {
            let expression = overlay_expression(css);
            let _ = tokio::time::timeout(options.timeout, world.eval(&page, expression)).await;
        }

        let settled_ms = settle_until_stable(&page, &world, options.settle).await;
        tracing::debug!(url, settled_ms, "document settled");

        if options.stealth
            && let Some(renderer) = crate::stealth::webgl_renderer(&page, &world).await
            && crate::stealth::is_software_renderer(&renderer)
        {
            // A residual software rasterizer is the one tell this build cannot remove without a GPU.
            // Reporting it is the difference between a hardening that mostly worked and a claim that
            // it always does.
            tracing::warn!(
                url,
                renderer,
                "stealth renderer is a software rasterizer; the WebGL fingerprint still reads as \
                 headless"
            );
        }

        if options.scroll {
            let budget = scroll_budget(options.timeout);
            let _ = tokio::time::timeout(budget, world.eval(&page, AUTO_SCROLL_EXPRESSION)).await;
            let _ = tokio::time::sleep(Duration::from_millis(300)).await;
        }

        // Actions run after the page has settled (so a selector exists) and before the body is read
        // (so the body is the one the caller asked for).
        let action_results = if actions.is_empty() {
            Vec::new()
        } else {
            let results = crate::action::execute(&page, &world, actions).await;
            let failed = results.iter().filter(|result| !result.success).count();
            tracing::debug!(total = results.len(), failed, "browser actions complete");
            // A click can replace the document; wait for it to settle again, bounded.
            let re_settle = POST_ACTION_SETTLE.min(options.settle);
            settle_until_stable(&page, &world, re_settle).await;
            results
        };

        let screenshot = if screenshot {
            match screenshot_base64(&page).await {
                Ok(encoded) => Some(encoded),
                Err(error) => {
                    tracing::warn!(url, error = %error, "could not capture the page screenshot");
                    None
                }
            }
        } else {
            None
        };

        let html = tokio::time::timeout(
            options.timeout,
            world.value::<String>(&page, crate::browser::world::CONTENT_EXPRESSION),
        )
        .await
        .map_err(|_| RenderError::Failed(format!("browser did not return content for {url}")))?
        .map_err(|error| {
            RenderError::Failed(format!("browser could not read content for {url}: {error}"))
        })?;

        let doctype = read_doctype(&page, &world).await;
        let html = prepend_doctype(html, doctype.as_deref());

        let final_url = page
            .url()
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| url.to_string());
        let main = main_response.lock().ok().and_then(|guard| guard.clone());

        self.release_page(page).await;
        if let Some(watcher) = watcher.take() {
            watcher.abort();
        }

        Ok(RenderedPage {
            content: PageContent {
                final_url,
                html,
                status: main.as_ref().map(|main| main.status),
                content_type: main.map(|main| main.mime_type),
            },
            action_results,
            screenshot,
        })
    }

    async fn acquire_page(&self, timeout: Duration, url: &str) -> Result<Page, RenderError> {
        let reused = {
            self.pages
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .pop()
        };
        if let Some(page) = reused
            && page.goto("about:blank").await.is_ok()
        {
            return Ok(page);
        }
        tokio::time::timeout(timeout, self.browser.new_page("about:blank"))
            .await
            .map_err(|_| {
                RenderError::Failed(format!(
                    "browser did not open {url} within {}ms",
                    timeout.as_millis()
                ))
            })?
            .map_err(|error| RenderError::Failed(format!("browser could not open {url}: {error}")))
    }

    async fn release_page(&self, page: Page) {
        let _ = page.goto("about:blank").await;
        let mut pages = self
            .pages
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if pages.len() < self.page_pool_limit {
            pages.push(page);
        }
    }

    /// Shut the browser down deterministically.
    pub async fn close(mut self) {
        let pages = std::mem::take(
            &mut *self
                .pages
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()),
        );
        for page in pages {
            let _ = page.close().await;
        }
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
    launch_with(source, true, PAGE_POOL_LIMIT, None).await
}

/// Launch a session whose pages default to the stealth fingerprint, claiming `timezone`.
pub async fn launch_stealth(
    source: &BrowserSource,
    timezone: &str,
    proxy: Option<&str>,
) -> Result<BrowserSession, String> {
    launch_with_options(source, true, PAGE_POOL_LIMIT, true, timezone, proxy).await
}

/// Launch `source` with explicit window and page-pool options.
pub async fn launch_with(
    source: &BrowserSource,
    headless: bool,
    page_pool_limit: usize,
    proxy: Option<&str>,
) -> Result<BrowserSession, String> {
    launch_with_options(
        source,
        headless,
        page_pool_limit,
        false,
        crate::stealth::DEFAULT_TIMEZONE,
        proxy,
    )
    .await
}

/// The full launch: window, pool, and whether the session hardens its fingerprint.
pub async fn launch_with_options(
    source: &BrowserSource,
    headless: bool,
    page_pool_limit: usize,
    stealth: bool,
    timezone: &str,
    proxy: Option<&str>,
) -> Result<BrowserSession, String> {
    let profile_dir = unique_profile_dir();
    std::fs::create_dir_all(&profile_dir)
        .map_err(|error| format!("could not create browser profile dir: {error}"))?;
    // Bound before the launch so a failed launch removes the directory too.
    let profile = TempProfile(profile_dir.clone());

    // `disable_default_args` is what makes removing `--enable-automation` possible: the crate adds
    // its whole default set or none of it, so the set is re-stated in `BASE_FLAGS`.
    let mut builder = BrowserConfig::builder()
        .disable_default_args()
        .chrome_executable(source.executable())
        .user_data_dir(&profile_dir);
    builder = if headless {
        builder.new_headless_mode()
    } else {
        builder.with_head()
    };
    for flag in launch_flags(stealth) {
        builder = builder.arg(flag);
    }
    let mut extension = None;
    if stealth {
        builder = builder.arg(crate::stealth::window_size_arg());

        // `window.chrome.runtime` is present on a browser with an extension and absent on one
        // without. Loading a real, inert extension makes it real; fabricating the object in JS does
        // not (the id and the methods would be missing).
        let dir = unique_profile_dir();
        match crate::stealth::install_extension(&dir) {
            Ok(path) => {
                builder = builder.extension(path.to_string_lossy().to_string());
                extension = Some(TempProfile(dir));
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    "stealth: could not install the session extension; chrome.runtime stays absent"
                );
            }
        }
    }
    if let Some(proxy) = proxy.filter(|proxy| !proxy.trim().is_empty()) {
        // Chrome does not accept inline credentials here; the URL this receives has them removed,
        // and a proxy that demands auth will answer 407 (reported as a page failure).
        builder = builder.arg(format!("--proxy-server={proxy}"));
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
        _profile: Some(profile),
        _extension: extension,
        user_agent,
        pages: Mutex::new(Vec::new()),
        page_pool_limit: page_pool_limit.max(1),
        stealth_timezone: timezone.to_string(),
    })
}

/// Attach to an already running Chrome DevTools endpoint.
pub async fn connect(url: &str, page_pool_limit: usize) -> Result<BrowserSession, String> {
    let (browser, mut handler) = Browser::connect(url)
        .await
        .map_err(|error| format!("browser connection failed: {error}"))?;
    let driver = tokio::spawn(async move {
        while let Some(event) = handler.next().await {
            if event.is_err() {
                break;
            }
        }
    });
    let user_agent = probe_user_agent(&browser).await;
    Ok(BrowserSession {
        browser,
        driver,
        _profile: None,
        _extension: None,
        user_agent,
        pages: Mutex::new(Vec::new()),
        page_pool_limit: page_pool_limit.max(1),
        stealth_timezone: crate::stealth::DEFAULT_TIMEZONE.to_string(),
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
async fn settle_until_stable(
    page: &chromiumoxide::Page,
    world: &crate::browser::world::World,
    budget: Duration,
) -> u64 {
    let started = Instant::now();
    tokio::time::sleep(FIRST_PAINT).await;

    let mut last: Option<usize> = None;
    let mut stable: u8 = 0;
    while started.elapsed() < budget {
        tokio::time::sleep(SAMPLE_INTERVAL).await;
        let length = text_length(page, world).await;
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

/// Capture the page as a full-page PNG, base64-encoded for the JSON payload.
async fn screenshot_base64(page: &chromiumoxide::Page) -> Result<String, String> {
    crate::action::capture(page).await
}

/// The document's rendered text length, or zero when it cannot be read.
async fn text_length(page: &chromiumoxide::Page, world: &crate::browser::world::World) -> usize {
    world
        .eval(page, TEXT_LENGTH_EXPRESSION)
        .await
        .ok()
        .and_then(|value| value.as_i64())
        .unwrap_or(0) as usize
}

/// Read the browser's own user agent over CDP.
async fn probe_user_agent(browser: &Browser) -> Option<String> {
    let page = browser.new_page("about:blank").await.ok()?;
    // Our own blank page, but the read still goes through the world: one evaluation path means the
    // "no main-world evaluation" rule has no exceptions to remember.
    let world = crate::browser::world::World::open(&page).await.ok()?;
    let user_agent = world
        .value::<String>(&page, "navigator.userAgent")
        .await
        .ok();
    let _ = page.clone().close().await;
    user_agent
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

/// Subscribe to network responses before navigation and keep the first document response.
async fn watch_main_document(
    page: &Page,
) -> (
    Arc<Mutex<Option<MainResponse>>>,
    Option<tokio::task::JoinHandle<()>>,
) {
    let state = Arc::new(Mutex::new(None));
    if page.execute(NetworkEnable::default()).await.is_err() {
        return (state, None);
    }
    let Ok(mut events) = page.event_listener::<EventResponseReceived>().await else {
        return (state, None);
    };
    let state_for_task = Arc::clone(&state);
    let handle = tokio::spawn(async move {
        while let Some(event) = events.next().await {
            if event.r#type != ResourceType::Document {
                continue;
            }
            let mut guard = match state_for_task.lock() {
                Ok(guard) => guard,
                Err(_) => break,
            };
            if guard.is_none() {
                *guard = Some(MainResponse {
                    mime_type: event.response.mime_type.clone(),
                    status: u16::try_from(event.response.status).unwrap_or(0),
                });
            }
        }
    });
    (state, Some(handle))
}

async fn wait_for_main_response(state: &Arc<Mutex<Option<MainResponse>>>) -> Option<MainResponse> {
    let deadline = Instant::now() + MAIN_RESPONSE_BUDGET;
    loop {
        if let Ok(guard) = state.lock()
            && let Some(main) = guard.clone()
        {
            return Some(main);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Prepend a doctype only when the serialiser did not already include one.
///
/// Chromium's `content()` is the outerHTML of `<html>` in the version kage measured, but newer
/// builds include the doctype in the serialised document. Both shapes occur, so check instead of
/// assuming either.
fn prepend_doctype(html: String, doctype: Option<&str>) -> String {
    let Some(doctype) = doctype else {
        return html;
    };
    if html
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("<!doctype")
    {
        return html;
    }
    format!("{doctype}\n{html}")
}

fn is_html(content_type: &str) -> bool {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    mime.is_empty() || mime == "text/html" || mime == "application/xhtml+xml"
}

async fn read_doctype(page: &Page, world: &crate::browser::world::World) -> Option<String> {
    let value = world.eval(page, DOCTYPE_EXPRESSION).await.ok()?;
    let value = value.as_str()?.to_string();
    if value.is_empty() {
        return None;
    }
    let parts: Vec<String> = serde_json::from_str(&value).ok()?;
    render_doctype(&parts)
}

/// Rebuild a doctype from its DOM parts, dropping anything that could break the token.
fn render_doctype(parts: &[String]) -> Option<String> {
    let name = parts.first()?;
    let public_id = parts.get(1).map(String::as_str).unwrap_or_default();
    let system_id = parts.get(2).map(String::as_str).unwrap_or_default();
    if !valid_doctype_name(name) || !valid_doctype_id(public_id) || !valid_doctype_id(system_id) {
        return None;
    }
    let mut out = format!("<!DOCTYPE {name}");
    if !public_id.is_empty() {
        out.push_str(&format!(" PUBLIC \"{public_id}\""));
        if !system_id.is_empty() {
            out.push_str(&format!(" \"{system_id}\""));
        }
    } else if !system_id.is_empty() {
        out.push_str(&format!(" SYSTEM \"{system_id}\""));
    }
    out.push('>');
    Some(out)
}

fn valid_doctype_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 32 && name.bytes().all(|byte| byte.is_ascii_alphabetic())
}

fn valid_doctype_id(id: &str) -> bool {
    id.len() <= 256
        && id.bytes().all(|byte| {
            (0x20..=0x7e).contains(&byte) && !matches!(byte, b'"' | b'\'' | b'<' | b'>')
        })
}

fn overlay_expression(css: &str) -> String {
    let css = serde_json::to_string(css).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"() => {{
            const id = "ferret-overlays";
            let style = document.getElementById(id);
            if (!style) {{
                style = document.createElement("style");
                style.id = id;
                (document.head || document.documentElement).appendChild(style);
            }}
            style.textContent = {css};
            return true;
        }}"#
    )
}

fn scroll_budget(timeout: Duration) -> Duration {
    let half = timeout / 2;
    let floor = Duration::from_secs(3);
    let ceiling = Duration::from_secs(10);
    half.max(floor).min(ceiling)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_doctype_is_not_duplicated() {
        let html = "<!DOCTYPE html><html></html>".to_string();
        assert_eq!(
            prepend_doctype(html, Some("<!DOCTYPE html>")),
            "<!DOCTYPE html><html></html>"
        );
        let bare = "<html></html>".to_string();
        assert_eq!(
            prepend_doctype(bare, Some("<!DOCTYPE html>")),
            "<!DOCTYPE html>\n<html></html>"
        );
        assert_eq!(
            prepend_doctype("<html></html>".to_string(), None),
            "<html></html>"
        );
    }

    #[test]
    fn a_doctype_is_rebuilt_from_its_parts() {
        let doctype =
            render_doctype(&["html".to_string(), String::new(), String::new()]).expect("doctype");
        assert_eq!(doctype, "<!DOCTYPE html>");

        let legacy = render_doctype(&[
            "html".to_string(),
            "-//W3C//DTD HTML 4.01 Transitional//EN".to_string(),
            "http://www.w3.org/TR/html4/loose.dtd".to_string(),
        ])
        .expect("legacy");
        assert!(legacy.contains("PUBLIC"));
        assert!(legacy.contains("SYSTEM") || legacy.contains("http://www.w3.org"));
    }

    #[test]
    fn a_doctype_with_an_injected_quote_is_dropped() {
        assert!(
            render_doctype(&["html\"><script>".to_string(), String::new(), String::new(),])
                .is_none()
        );
        assert!(
            render_doctype(&["html".to_string(), "bad\"id".to_string(), String::new(),]).is_none()
        );
    }

    #[test]
    fn html_content_types_are_recognised() {
        assert!(is_html("text/html"));
        assert!(is_html("text/html; charset=utf-8"));
        assert!(is_html("application/xhtml+xml"));
        assert!(is_html(""));
        assert!(!is_html("application/pdf"));
        assert!(!is_html("image/png"));
    }

    #[test]
    fn the_scroll_budget_is_bounded() {
        assert_eq!(
            scroll_budget(Duration::from_secs(1)),
            Duration::from_secs(3)
        );
        assert_eq!(
            scroll_budget(Duration::from_secs(30)),
            Duration::from_secs(10)
        );
        assert_eq!(scroll_budget(Duration::ZERO), Duration::from_secs(3));
    }

    #[test]
    fn the_render_defaults_keep_downloads_allowed() {
        let options = RenderOptions::default();
        assert!(
            options.allow_downloads,
            "ordinary fetch keeps Chrome's default"
        );
        assert!(!options.scroll);
    }

    /// The command line is where `--enable-automation` lived; a page sees its effects, so the list
    /// is pinned rather than trusted.
    #[test]
    fn the_launch_never_advertises_automation() {
        for stealth in [false, true] {
            let flags = launch_flags(stealth);
            assert!(
                !flags.iter().any(|flag| flag.contains("enable-automation")),
                "stealth={stealth}: {flags:?}"
            );
            // What the driver's default set carried that a page could observe.
            assert!(
                !flags.iter().any(|flag| flag.starts_with("--lang=en_US")),
                "the language must agree with the UA: {flags:?}"
            );
            assert!(flags.contains(&"--lang=en-US"), "{flags:?}");
        }
        // A hardened launch keeps the GPU path; a plain render keeps `--disable-gpu`.
        assert!(launch_flags(true).contains(&"--use-gl=angle"));
        assert!(!launch_flags(true).contains(&"--disable-gpu"));
        assert!(launch_flags(false).contains(&"--disable-gpu"));
        assert!(
            launch_flags(true)
                .iter()
                .any(|flag| flag.contains("AutomationControlled")),
            "the blink flag is still wanted: it is what clears the webdriver property"
        );
    }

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
