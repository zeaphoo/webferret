//! Where a page's HTML comes from.
//!
//! The crawl loop is written against this trait so a browser and an offline fixture share one
//! pipeline. `--no-render` selects the HTTP source; the fixture source is what keeps the end-to-end
//! test independent of a managed Chrome.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use ferret_fetch::browser::{
    BrowserManager, BrowserSession, PAGE_POOL_LIMIT, RenderError, RenderOptions,
};
use ferret_http::{HttpClient, HttpError};
use tokio::sync::Mutex;
use url::Url;

use crate::urlmap::UrlMap;

/// A page as the renderer produced it.
#[derive(Debug, Clone)]
pub struct RenderedPage {
    /// The URL after redirects.
    pub final_url: Url,
    /// The rendered HTML.
    pub html: String,
}

/// Why a page could not be rendered.
#[derive(Debug, thiserror::Error)]
pub enum PageError {
    /// The URL is a file, not an HTML page. The cloner hands it to the asset policy.
    #[error("not HTML ({content_type})")]
    NotHtml {
        /// The response's content type.
        content_type: String,
    },
    /// The origin answered a status the crawl treats as a failure.
    #[error("HTTP {0}")]
    Status(u16),
    /// The transport failed.
    #[error("{0}")]
    Transport(String),
    /// No managed browser is installed.
    #[error("no browser engine is installed: {0}")]
    BrowserUnavailable(String),
    /// The page source has no page for this URL (fixtures).
    #[error("no fixture page for {0}")]
    MissingFixture(String),
    /// The render was cancelled.
    #[error("cancelled")]
    Cancelled,
}

/// A source of rendered pages.
#[async_trait]
pub trait PageSource: Send + Sync {
    /// Render one page.
    async fn render(&self, url: &Url) -> Result<RenderedPage, PageError>;

    /// Release any resources the source owns.
    async fn close(&self);
}

/// Fetch raw HTML over the plain HTTP client. This is `--no-render`: a static docs site does not need
/// a browser, and the offline tests need a source that never launches one.
#[derive(Debug, Clone)]
pub struct HttpPageSource {
    http: HttpClient,
}

impl HttpPageSource {
    /// Build a source over the shared client.
    #[must_use]
    pub fn new(http: HttpClient) -> Self {
        Self { http }
    }
}

#[async_trait]
impl PageSource for HttpPageSource {
    async fn render(&self, url: &Url) -> Result<RenderedPage, PageError> {
        let response = self
            .http
            .get(
                url.as_str(),
                &[("Accept", "text/html,application/xhtml+xml,*/*;q=0.8")],
            )
            .await
            .map_err(map_http_error)?;
        if !(200..300).contains(&response.status) {
            return Err(PageError::Status(response.status));
        }
        let content_type = response.content_type.clone().unwrap_or_default();
        let is_html = content_type.contains("html")
            || content_type.contains("xml")
            || response.text().trim_start().starts_with('<');
        if !is_html {
            return Err(PageError::NotHtml { content_type });
        }
        let final_url = Url::parse(&response.final_url).unwrap_or_else(|_| url.clone());
        Ok(RenderedPage {
            final_url,
            html: response.text(),
        })
    }

    async fn close(&self) {}
}

/// Render through the managed Chrome. One session is launched lazily and reused; the clone's
/// concurrency limit is what bounds the work, not a browser per page.
pub struct BrowserPageSource {
    manager: BrowserManager,
    session: Mutex<Option<Arc<BrowserSession>>>,
    options: RenderOptions,
    headless: bool,
    page_pool_limit: usize,
    control_url: Option<String>,
}

impl std::fmt::Debug for BrowserPageSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserPageSource").finish_non_exhaustive()
    }
}

impl BrowserPageSource {
    /// Whether a managed browser is installed. A clone checks this before writing anything.
    #[must_use]
    pub fn available(&self) -> bool {
        self.control_url.is_some() || self.manager.resolve().is_some()
    }

    /// Build a source from the configured browser manager with the default render options.
    #[must_use]
    pub fn new(manager: BrowserManager) -> Self {
        Self::with_options(manager, RenderOptions::default())
    }

    /// Build a source with explicit render options.
    #[must_use]
    pub fn with_options(manager: BrowserManager, options: RenderOptions) -> Self {
        Self::with_launch(manager, options, true, PAGE_POOL_LIMIT, None)
    }

    /// Build a source with explicit render, window and page-pool options.
    #[must_use]
    pub fn with_launch(
        manager: BrowserManager,
        options: RenderOptions,
        headless: bool,
        page_pool_limit: usize,
        control_url: Option<String>,
    ) -> Self {
        Self {
            manager,
            session: Mutex::new(None),
            options,
            headless,
            page_pool_limit,
            control_url,
        }
    }

    async fn session(&self) -> Result<Arc<BrowserSession>, PageError> {
        let mut guard = self.session.lock().await;
        if let Some(session) = guard.as_ref() {
            return Ok(Arc::clone(session));
        }
        let session = if let Some(url) = &self.control_url {
            self.manager
                .connect(url, self.page_pool_limit)
                .await
                .map_err(|error| PageError::BrowserUnavailable(error.to_string()))?
        } else {
            let Some(source) = self.manager.resolve() else {
                return Err(PageError::BrowserUnavailable(
                    "run `ferret browser install`".to_string(),
                ));
            };
            self.manager
                .launch_with(&source, self.headless, self.page_pool_limit)
                .await
                .map_err(|error| PageError::BrowserUnavailable(error.to_string()))?
        };
        let session = Arc::new(session);
        *guard = Some(Arc::clone(&session));
        Ok(session)
    }
}

#[async_trait]
impl PageSource for BrowserPageSource {
    async fn render(&self, url: &Url) -> Result<RenderedPage, PageError> {
        let session = self.session().await?;
        let page = session
            .fetch_html_with_options(url.as_str(), &self.options)
            .await
            .map_err(|error| match error {
                RenderError::NotHtml { content_type, .. } => PageError::NotHtml { content_type },
                RenderError::Failed(message) => PageError::Transport(message),
            })?;
        let final_url = Url::parse(&page.final_url).unwrap_or_else(|_| url.clone());
        Ok(RenderedPage {
            final_url,
            html: page.html,
        })
    }

    async fn close(&self) {
        // An attached browser belongs to its user; only a session we launched is ours to close.
        if self.control_url.is_some() {
            return;
        }
        let session = self.session.lock().await.take();
        if let Some(session) = session
            && let Ok(session) = Arc::try_unwrap(session)
        {
            session.close().await;
        }
    }
}

/// An in-memory page source for tests and for replaying a captured fixture.
#[derive(Debug, Clone, Default)]
pub struct FixturePageSource {
    pages: Arc<HashMap<String, String>>,
}

impl FixturePageSource {
    /// Build a source from URL → HTML pairs.
    #[must_use]
    pub fn new(pages: HashMap<String, String>) -> Self {
        Self {
            pages: Arc::new(pages),
        }
    }
}

#[async_trait]
impl PageSource for FixturePageSource {
    async fn render(&self, url: &Url) -> Result<RenderedPage, PageError> {
        let html = self
            .pages
            .get(url.as_str())
            .or_else(|| self.pages.get(url.as_str().trim_end_matches('/')))
            .ok_or_else(|| PageError::MissingFixture(url.to_string()))?;
        Ok(RenderedPage {
            final_url: url.clone(),
            html: html.clone(),
        })
    }

    async fn close(&self) {}
}

/// Build the fixture map keyed the way the crawl keys pages: the canonical URL.
#[must_use]
pub fn fixture_map(pages: impl IntoIterator<Item = (String, String)>) -> HashMap<String, String> {
    pages
        .into_iter()
        .filter_map(|(raw, html)| {
            UrlMap::parse_seed(&raw)
                .ok()
                .map(|url| (url.to_string(), html))
        })
        .collect()
}

fn map_http_error(error: HttpError) -> PageError {
    match error {
        HttpError::Timeout { .. } => PageError::Transport("timeout".to_string()),
        HttpError::TooLarge { .. } => PageError::Transport("page is over the byte cap".to_string()),
        other => PageError::Transport(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_fixture_source_returns_the_page_and_canonicalises_its_key() {
        let mut pages = HashMap::new();
        pages.insert(
            "https://example.com/docs".to_string(),
            "<h1>docs</h1>".to_string(),
        );
        let source = FixturePageSource::new(pages);
        let url = Url::parse("https://example.com/docs/").expect("url");
        let page = source.render(&url).await.expect("page");
        assert_eq!(page.html, "<h1>docs</h1>");
    }

    #[tokio::test]
    async fn a_missing_fixture_is_a_named_error() {
        let source = FixturePageSource::default();
        let url = Url::parse("https://example.com/missing").expect("url");
        assert!(matches!(
            source.render(&url).await,
            Err(PageError::MissingFixture(_))
        ));
    }

    #[test]
    fn the_fixture_map_keys_by_canonical_url() {
        let map = fixture_map([("example.com/docs/".to_string(), "<p>x</p>".to_string())]);
        assert!(map.contains_key("https://example.com/docs/"));
    }
}
