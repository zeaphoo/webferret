//! The clone loop.
//!
//! Two work sets — pages and assets — are drained by a small coordinator. Each job takes one item
//! from a frontier, does its work against shared state, and returns; the coordinator only fills the
//! two `JoinSet`s and reaps completions. That shape lets a page render while an asset downloads,
//! without a worker owning a queue of its own.
//!
//! A page job offers its discovered pages and assets to the frontier as it rewrites them, so the
//! coordinator sees new work as soon as the page's HTML has been transformed. A failed page stays
//! pending; a failed asset is recorded and marked done so the next run does not retry a 404 forever.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ferret_fetch::robots::Robots;
use ferret_fetch::ssrf::{
    ResolvedGuard, ServeTargetPolicy, SystemResolver, guard_fetch_url, guard_resolved_target,
};
use ferret_http::HttpClient;
use sha2::{Digest, Sha256};
use tokio::task::JoinSet;
use url::Url;

use crate::asset::{AssetDownloader, AssetError, AssetPolicy, SkipReason};
use crate::frontier::{AssetItem, Frontier, PageItem, PendingItem, StateError};
use crate::render::{PageError, PageSource};
use crate::rewrite::{ReferenceKind, RewriteError, RewriteOptions, rewrite, rewrite_stylesheet};
use crate::urlmap::{Scope, UrlMap, UrlMapError};

/// One clone's knobs. Per-run flags overlay these; the defaults are what a caller gets with no flags.
#[derive(Debug, Clone)]
pub struct CloneConfig {
    /// Root directory; the mirror lands under `<out_dir>/<seed-host>/`.
    pub out_dir: PathBuf,
    /// Reserved directory for assets and crawl state.
    pub reserved: String,
    /// Site scope rules.
    pub scope: Scope,
    /// Page budget (0 = unlimited).
    pub max_pages: usize,
    /// Link depth cap (0 = unlimited).
    pub max_depth: usize,
    /// Concurrent page jobs.
    pub page_workers: usize,
    /// Concurrent asset jobs.
    pub asset_workers: usize,
    /// Crawl-delay override; `None` means honour robots.txt.
    pub crawl_delay: Option<Duration>,
    /// Honour robots.txt.
    pub respect_robots: bool,
    /// Seed from sitemaps.
    pub follow_sitemap: bool,
    /// Resume from the state file.
    pub resume: bool,
    /// Re-render pages in place.
    pub refresh: bool,
    /// Delete the host tree first.
    pub force: bool,
    /// Write the state file at the end.
    pub persist: bool,
    /// Asset selection policy.
    pub asset_policy: AssetPolicy,
    /// Unwrap `<noscript>` content instead of dropping it.
    pub keep_noscript: bool,
    /// Inject the mobile viewport and readable-layout stylesheet.
    pub mobile_readable: bool,
    /// Remove known consent/chat/newsletter overlays while rendering and during rewrite.
    pub remove_overlays: bool,
    /// Extra CSS selectors to hide in addition to the built-in overlay list.
    pub hide_selectors: Vec<String>,
}

impl CloneConfig {
    /// The defaults for a seed's parent directory.
    #[must_use]
    pub fn new(out_dir: impl Into<PathBuf>) -> Self {
        Self {
            out_dir: out_dir.into(),
            reserved: "_ferret".to_string(),
            scope: Scope::default(),
            max_pages: 0,
            max_depth: 0,
            page_workers: 2,
            asset_workers: 4,
            crawl_delay: None,
            respect_robots: true,
            follow_sitemap: true,
            resume: true,
            refresh: false,
            force: false,
            persist: true,
            asset_policy: AssetPolicy::default(),
            keep_noscript: false,
            mobile_readable: false,
            remove_overlays: true,
            hide_selectors: Vec::new(),
        }
    }
}

/// One thing that failed, kept for the end-of-run report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// `page` or `asset`.
    pub kind: &'static str,
    /// The URL that failed.
    pub url: String,
    /// The page that referenced it, when known.
    pub referer: Option<String>,
    /// A short reason.
    pub reason: String,
}

/// Counters for one run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloneStats {
    /// Page documents written.
    pub pages: usize,
    /// Distinct page paths, ignoring query-string variants.
    pub page_paths: usize,
    /// Pages stored as a hard link to identical content.
    pub pages_linked: usize,
    /// Assets written.
    pub assets: usize,
    /// Assets left out because they exceeded the cap.
    pub assets_skipped: usize,
    /// Pages that could not be rendered or written.
    pub page_errors: usize,
    /// Assets that could not be downloaded.
    pub asset_errors: usize,
    /// Pages robots.txt disallowed.
    pub robots_skipped: usize,
    /// Known obstruction overlays removed from saved pages.
    pub overlays_removed: usize,
    /// Individual failures, capped at 100.
    pub failures: Vec<Failure>,
}

impl CloneStats {
    fn record_failure(&mut self, failure: Failure) {
        if self.failures.len() < 100 {
            self.failures.push(failure);
        }
    }
}

/// The outcome of a clone.
#[derive(Debug, Clone)]
pub struct CloneResult {
    /// The mirror root.
    pub mirror: PathBuf,
    /// Counters and failures.
    pub stats: CloneStats,
}

/// Why a clone could not start or could not finish its own bookkeeping.
#[derive(Debug, thiserror::Error)]
pub enum CloneError {
    /// The mirror could not be created or read.
    #[error("i/o error at {path}: {source}")]
    Io {
        /// The path.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
    /// A URL could not be mapped to a path.
    #[error(transparent)]
    Url(#[from] UrlMapError),
    /// The state file was unreadable.
    #[error(transparent)]
    State(#[from] StateError),
    /// The HTML transform failed.
    #[error(transparent)]
    Rewrite(#[from] RewriteError),
}

/// State shared by every job.
struct Shared {
    seed: Url,
    config: CloneConfig,
    map: UrlMap,
    mirror: PathBuf,
    source: Arc<dyn PageSource>,
    http: HttpClient,
    downloader: AssetDownloader,
    robots: Mutex<Robots>,
    frontier: Mutex<Frontier>,
    stats: Mutex<CloneStats>,
    seen_content: Mutex<HashMap<String, PathBuf>>,
    seen_page_paths: Mutex<HashSet<String>>,
    written_assets: Mutex<HashSet<String>>,
    write_lock: Mutex<()>,
    last_page: tokio::sync::Mutex<Option<Instant>>,
    cancel: Arc<AtomicBool>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shared")
            .field("seed", &self.seed)
            .field("mirror", &self.mirror)
            .finish_non_exhaustive()
    }
}

impl Shared {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// A clone run.
pub struct Cloner {
    state_path: PathBuf,
    mirror: PathBuf,
    shared: Arc<Shared>,
    cancel: Arc<AtomicBool>,
}

impl std::fmt::Debug for Cloner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cloner")
            .field("mirror", &self.mirror)
            .finish_non_exhaustive()
    }
}

impl Cloner {
    /// Build a clone. No network is touched until [`Cloner::run`].
    pub fn new<S>(seed: Url, config: CloneConfig, source: S, http: HttpClient) -> Self
    where
        S: Into<Arc<dyn PageSource>>,
    {
        let host = seed.host_str().unwrap_or("site").to_string();
        let mirror = config.out_dir.join(&host);
        let state_path = mirror.join(&config.reserved).join("state.json");
        let map = UrlMap::new(seed.clone(), config.reserved.clone(), config.scope.clone());
        let downloader = AssetDownloader::new(http.clone(), config.asset_policy.clone(), 3);
        let source: Arc<dyn PageSource> = source.into();
        let cancel = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared {
            seed,
            config,
            map,
            mirror: mirror.clone(),
            source,
            http,
            downloader,
            robots: Mutex::new(Robots::default()),
            frontier: Mutex::new(Frontier::new()),
            stats: Mutex::new(CloneStats::default()),
            seen_content: Mutex::new(HashMap::new()),
            seen_page_paths: Mutex::new(HashSet::new()),
            written_assets: Mutex::new(HashSet::new()),
            write_lock: Mutex::new(()),
            last_page: tokio::sync::Mutex::new(None),
            cancel: Arc::clone(&cancel),
        });
        Self {
            state_path,
            mirror,
            shared,
            cancel,
        }
    }

    /// The mirror root this clone writes.
    #[must_use]
    pub fn mirror(&self) -> &Path {
        &self.mirror
    }

    /// The token an interrupt handler sets. The run stops taking new work and saves its state.
    #[must_use]
    pub fn cancel_token(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    /// Run until the frontier drains, the page budget is spent, or cancellation is requested.
    pub async fn run(self) -> Result<CloneResult, CloneError> {
        if self.shared.config.force {
            let _ = std::fs::remove_dir_all(&self.mirror);
        }
        std::fs::create_dir_all(self.mirror.join(&self.shared.config.reserved)).map_err(
            |source| CloneError::Io {
                path: self.mirror.clone(),
                source,
            },
        )?;

        if self.shared.config.resume && !self.shared.config.refresh {
            let mut frontier = lock(&self.shared.frontier);
            match frontier.load(&self.state_path) {
                Ok(()) => {}
                Err(error) => tracing::warn!(%error, "could not load clone state; starting fresh"),
            }
            frontier.set_seed(&self.shared.seed);
        }

        self.load_robots().await;
        self.offer_page(self.shared.seed.clone(), 0);
        if self.shared.config.follow_sitemap {
            let sitemaps = lock(&self.shared.robots).sitemaps().to_vec();
            let seeds = crate::sitemap::seeds(&self.shared.seed, sitemaps);
            let pages = crate::sitemap::collect(
                &self.shared.http,
                &self.shared.seed,
                &self.shared.map,
                seeds,
            )
            .await;
            for page in pages {
                self.offer_page(page, 1);
            }
        }
        self.requeue_unfinished();

        self.drain().await;

        if self.shared.config.persist {
            let frontier = lock(&self.shared.frontier);
            if let Err(error) = frontier.save(&self.state_path) {
                tracing::warn!(%error, "could not save clone state");
            }
        }

        self.shared.source.close().await;
        Ok(CloneResult {
            mirror: self.mirror,
            stats: lock(&self.shared.stats).clone(),
        })
    }

    async fn load_robots(&self) {
        if !self.shared.config.respect_robots {
            return;
        }
        let Some(host) = self.shared.seed.host_str() else {
            return;
        };
        let url = format!("{}://{host}/robots.txt", self.shared.seed.scheme());
        let robots = match self.shared.http.get(&url, &[]).await {
            Ok(response) if (200..300).contains(&response.status) => {
                Robots::parse(&response.text())
            }
            _ => Robots::default(),
        };
        *lock(&self.shared.robots) = robots;
    }

    fn offer_page(&self, url: Url, depth: usize) -> bool {
        let mut frontier = lock(&self.shared.frontier);
        offer_page_locked(&self.shared, &mut frontier, &url, depth)
    }

    fn requeue_unfinished(&self) {
        let unfinished = {
            let frontier = lock(&self.shared.frontier);
            frontier.unfinished().to_vec()
        };
        for item in unfinished {
            match item {
                PendingItem::Page { url, depth } => {
                    if let Ok(url) = Url::parse(&url) {
                        self.offer_page(url, depth);
                    }
                }
                PendingItem::Asset { url, referer } => {
                    let (Ok(url), Ok(referer)) = (Url::parse(&url), Url::parse(&referer)) else {
                        continue;
                    };
                    let mut frontier = lock(&self.shared.frontier);
                    offer_asset_locked(&self.shared, &mut frontier, &url, &referer);
                }
            }
        }
    }

    async fn drain(&self) {
        let mut pages: JoinSet<()> = JoinSet::new();
        let mut assets: JoinSet<()> = JoinSet::new();
        let page_workers = self.shared.config.page_workers.max(1);
        let asset_workers = self.shared.config.asset_workers.max(1);

        loop {
            if self.shared.cancelled() {
                break;
            }

            while pages.len() < page_workers {
                let item = { lock(&self.shared.frontier).take_page() };
                let Some(item) = item else {
                    break;
                };
                let shared = Arc::clone(&self.shared);
                pages.spawn(async move { process_page(shared, item).await });
            }
            while assets.len() < asset_workers {
                let item = { lock(&self.shared.frontier).take_asset() };
                let Some(item) = item else {
                    break;
                };
                let shared = Arc::clone(&self.shared);
                assets.spawn(async move { process_asset(shared, item).await });
            }

            if pages.is_empty() && assets.is_empty() {
                if lock(&self.shared.frontier).is_empty() {
                    break;
                }
                break;
            }

            if !pages.is_empty() && !assets.is_empty() {
                tokio::select! {
                    result = pages.join_next() => log_join(result),
                    result = assets.join_next() => log_join(result),
                }
            } else if !pages.is_empty() {
                log_join(pages.join_next().await);
            } else {
                log_join(assets.join_next().await);
            }
        }

        if self.shared.cancelled() {
            pages.abort_all();
            assets.abort_all();
        }
        while let Some(result) = pages.join_next().await {
            log_join(Some(result));
        }
        while let Some(result) = assets.join_next().await {
            log_join(Some(result));
        }
    }
}

fn log_join(result: Option<Result<(), tokio::task::JoinError>>) {
    if let Some(Err(error)) = result {
        tracing::warn!(%error, "a clone job did not finish");
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn offer_page_locked(shared: &Shared, frontier: &mut Frontier, url: &Url, depth: usize) -> bool {
    if shared.config.max_depth > 0 && depth > shared.config.max_depth {
        return false;
    }
    let Ok(path) = shared.map.page_path(url) else {
        return false;
    };
    let key = path_key(&path);
    // Record a discovered-but-over-budget page before dropping it from this run. The local link is
    // still written, and a later run with a larger budget picks the page up from state.json.
    if shared.config.max_pages > 0 && frontier.page_offers() >= shared.config.max_pages {
        return frontier.reserve_page(key, url.clone(), depth);
    }
    frontier.offer_page(key, url.clone(), depth)
}

fn offer_asset_locked(shared: &Shared, frontier: &mut Frontier, url: &Url, referer: &Url) -> bool {
    if !shared.downloader.policy().want(url, &shared.map) {
        return false;
    }
    let Ok(path) = shared.map.asset_path(url) else {
        return false;
    };
    frontier.offer_asset(path_key(&path), url.clone(), referer.clone())
}

async fn process_page(shared: Arc<Shared>, page: PageItem) {
    if shared.cancelled() {
        return;
    }
    if shared.config.respect_robots && !lock(&shared.robots).is_allowed(page.url.path()) {
        increment(&shared.stats, |stats| stats.robots_skipped += 1);
        lock(&shared.frontier).mark_page_done(&page.key);
        return;
    }
    if !guard(&page.url).await {
        fail_page(&shared, &page.url, "refused by the address guard");
        lock(&shared.frontier).mark_page_done(&page.key);
        return;
    }
    wait_for_delay(&shared).await;

    let rendered = match shared.source.render(&page.url).await {
        Ok(rendered) => rendered,
        Err(PageError::NotHtml { .. }) => {
            lock(&shared.frontier).mark_page_done(&page.key);
            if shared.downloader.policy().want(&page.url, &shared.map) {
                let mut frontier = lock(&shared.frontier);
                offer_asset_locked(&shared, &mut frontier, &page.url, &page.url);
            }
            return;
        }
        Err(error) => {
            fail_page(&shared, &page.url, &error.to_string());
            return;
        }
    };

    let page_path = match shared.map.page_path(&page.url) {
        Ok(path) => path,
        Err(error) => {
            fail_page(&shared, &page.url, &error.to_string());
            lock(&shared.frontier).mark_page_done(&page.key);
            return;
        }
    };
    let base = if shared.map.in_scope(&rendered.final_url) {
        rendered.final_url.clone()
    } else {
        page.url.clone()
    };

    let sink_shared = Arc::clone(&shared);
    let map = shared.map.clone();
    let from_file = page_path.clone();
    let depth = page.depth;
    let max_depth = shared.config.max_depth;
    let rewrite_options = RewriteOptions {
        keep_noscript: shared.config.keep_noscript,
        mobile_readable: shared.config.mobile_readable,
        remove_overlays: shared.config.remove_overlays,
        hide_selectors: shared.config.hide_selectors.clone(),
    };
    let result = rewrite(
        &rendered.html,
        &base,
        &rewrite_options,
        move |url, kind| match kind {
            ReferenceKind::Page => {
                if !map.in_scope(url) || (max_depth > 0 && depth >= max_depth) {
                    return None;
                }
                let path = map.page_path(url).ok()?;
                let key = path_key(&path);
                let accepted = {
                    let mut frontier = lock(&sink_shared.frontier);
                    if frontier.is_seen(&key) {
                        true
                    } else {
                        offer_page_locked(&sink_shared, &mut frontier, url, depth + 1)
                    }
                };
                accepted.then(|| map.relative(&from_file, &path))
            }
            ReferenceKind::Asset => {
                if !sink_shared.downloader.policy().want(url, &map) {
                    return None;
                }
                let path = map.asset_path(url).ok()?;
                let key = path_key(&path);
                let accepted = {
                    let mut frontier = lock(&sink_shared.frontier);
                    if frontier.is_seen(&key) {
                        true
                    } else {
                        offer_asset_locked(&sink_shared, &mut frontier, url, &sink_shared.seed)
                    }
                };
                accepted.then(|| map.relative(&from_file, &path))
            }
        },
    );

    let outcome = match result {
        Ok(outcome) => outcome,
        Err(error) => {
            fail_page(&shared, &page.url, &error.to_string());
            return;
        }
    };
    increment(&shared.stats, |stats| {
        stats.overlays_removed += outcome.report.overlays_removed;
    });
    let linked = match write_page(&shared, &page_path, outcome.html.as_bytes()) {
        Ok(linked) => linked,
        Err(error) => {
            fail_page(&shared, &page.url, &error.to_string());
            return;
        }
    };

    {
        let mut frontier = lock(&shared.frontier);
        frontier.mark_page_visited(&page.key);
    }
    let path_key = shared
        .map
        .page_path_without_query(&page.url)
        .map(|path| path_key(&path))
        .unwrap_or_else(|_| page.key.clone());
    let new_path = lock(&shared.seen_page_paths).insert(path_key);
    increment(&shared.stats, |stats| {
        stats.pages += 1;
        if new_path {
            stats.page_paths += 1;
        }
        if linked {
            stats.pages_linked += 1;
        }
    });
}

async fn process_asset(shared: Arc<Shared>, asset: AssetItem) {
    if shared.cancelled() {
        return;
    }
    if !guard(&asset.url).await {
        fail_asset(&shared, &asset, "refused by the address guard");
        lock(&shared.frontier).mark_asset_done(&asset.key);
        return;
    }
    let fetched = match shared
        .downloader
        .fetch(&asset.url, Some(&asset.referer))
        .await
    {
        Ok(fetched) => fetched,
        Err(AssetError::TooLarge(_)) => {
            increment(&shared.stats, |stats| stats.assets_skipped += 1);
            lock(&shared.frontier).mark_asset_done(&asset.key);
            return;
        }
        Err(error) => {
            fail_asset(&shared, &asset, &error.to_string());
            lock(&shared.frontier).mark_asset_done(&asset.key);
            return;
        }
    };

    let path = match shared.map.asset_path(&asset.url) {
        Ok(path) => path,
        Err(error) => {
            fail_asset(&shared, &asset, &error.to_string());
            lock(&shared.frontier).mark_asset_done(&asset.key);
            return;
        }
    };

    let body = if fetched.is_css {
        let text = String::from_utf8_lossy(&fetched.body);
        let sink_shared = Arc::clone(&shared);
        let map = shared.map.clone();
        let from_file = path.clone();
        let stylesheet_url = asset.url.clone();
        let referer = asset.url.clone();
        rewrite_stylesheet(&text, &stylesheet_url, move |url, kind| {
            if kind != ReferenceKind::Asset {
                return Some(url.to_string());
            }
            if !sink_shared.downloader.policy().want(url, &map) {
                return Some(url.to_string());
            }
            let target = map.asset_path(url).ok()?;
            let key = path_key(&target);
            let accepted = {
                let mut frontier = lock(&sink_shared.frontier);
                if frontier.is_seen(&key) {
                    true
                } else {
                    offer_asset_locked(&sink_shared, &mut frontier, url, &referer)
                }
            };
            accepted.then(|| map.relative(&from_file, &target))
        })
        .into_bytes()
    } else {
        fetched.body.to_vec()
    };

    if let Err(error) = write_file(&shared, &path, &body) {
        fail_asset(&shared, &asset, &error.to_string());
        lock(&shared.frontier).mark_asset_done(&asset.key);
        return;
    }
    lock(&shared.frontier).mark_asset_done(&asset.key);
    lock(&shared.written_assets).insert(asset.key.clone());
    increment(&shared.stats, |stats| stats.assets += 1);
}

async fn guard(url: &Url) -> bool {
    if guard_fetch_url(url.as_str(), "url", false)
        .allowed()
        .is_none()
    {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let policy = ServeTargetPolicy {
        bind_is_loopback: true,
        allow_local_targets: false,
    };
    !matches!(
        guard_resolved_target(host, "url", false, policy, &SystemResolver).await,
        ResolvedGuard::Refused(_)
    )
}

async fn wait_for_delay(shared: &Shared) {
    let delay = shared.config.crawl_delay.or_else(|| {
        lock(&shared.robots)
            .crawl_delay()
            .filter(|seconds| *seconds > 0.0)
            .map(Duration::from_secs_f64)
    });
    let mut last = shared.last_page.lock().await;
    if let (Some(delay), Some(previous)) = (delay, *last) {
        let elapsed = previous.elapsed();
        if elapsed < delay {
            tokio::time::sleep(delay - elapsed).await;
        }
    }
    *last = Some(Instant::now());
}

fn write_page(shared: &Shared, path: &Path, data: &[u8]) -> Result<bool, std::io::Error> {
    let _guard = lock(&shared.write_lock);
    let mut digest = Sha256::new();
    digest.update(data);
    let hash = format!("{:x}", digest.finalize());
    {
        let seen = lock(&shared.seen_content);
        if let Some(canonical) = seen.get(&hash)
            && canonical != path
        {
            let full = shared.mirror.join(path);
            let canonical_full = shared.mirror.join(canonical);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let _ = std::fs::remove_file(&full);
            if std::fs::hard_link(&canonical_full, &full).is_ok() {
                return Ok(true);
            }
        }
    }
    write_file(shared, path, data)?;
    lock(&shared.seen_content).insert(hash, path.to_path_buf());
    Ok(false)
}

fn write_file(shared: &Shared, path: &Path, data: &[u8]) -> Result<(), std::io::Error> {
    let full = shared.mirror.join(path);
    if !full.starts_with(&shared.mirror) {
        return Err(std::io::Error::other(
            "refusing to write outside the mirror",
        ));
    }
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(full, data)
}

fn increment(stats: &Mutex<CloneStats>, update: impl FnOnce(&mut CloneStats)) {
    update(&mut lock(stats));
}

fn fail_page(shared: &Shared, url: &Url, reason: &str) {
    {
        let mut stats = lock(&shared.stats);
        stats.page_errors += 1;
        stats.record_failure(Failure {
            kind: "page",
            url: url.to_string(),
            referer: None,
            reason: reason.to_string(),
        });
    }
    tracing::warn!(%url, reason, "page failed");
}

fn fail_asset(shared: &Shared, asset: &AssetItem, reason: &str) {
    {
        let mut stats = lock(&shared.stats);
        stats.asset_errors += 1;
        stats.record_failure(Failure {
            kind: "asset",
            url: asset.url.to_string(),
            referer: Some(asset.referer.to_string()),
            reason: reason.to_string(),
        });
    }
    tracing::warn!(url = %asset.url, reason, "asset failed");
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// A human label for an asset policy refusal, for callers that report skipped references.
#[must_use]
pub fn skip_label(reason: SkipReason) -> &'static str {
    reason.as_str()
}
