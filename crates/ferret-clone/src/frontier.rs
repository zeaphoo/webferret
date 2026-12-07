//! The frontier: what has been seen, what has been written, and what is still owed.
//!
//! Pages and assets are both recorded. kage's state remembers pages only, which leaves a small hole:
//! a page can be written before its assets finish, and a resumed run skips the page, so the asset is
//! never retried. Here a pending item is typed, and the state file round-trips both kinds.
//!
//! The state file is advisory. A missing file is a fresh run; a corrupt one is a warning and a fresh
//! run, never a reason to refuse a mirror.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use url::Url;

/// One unit of unfinished work, as stored in `state.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PendingItem {
    /// A page to render.
    Page {
        /// Canonical URL.
        url: String,
        /// Distance from the seed.
        depth: usize,
    },
    /// An asset to download.
    Asset {
        /// Canonical URL.
        url: String,
        /// The page or stylesheet that referenced it.
        referer: String,
    },
}

/// A page taken from the frontier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageItem {
    /// The output-path key.
    pub key: String,
    /// The canonical URL.
    pub url: Url,
    /// Distance from the seed.
    pub depth: usize,
}

/// An asset taken from the frontier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetItem {
    /// The output-path key.
    pub key: String,
    /// The canonical URL.
    pub url: Url,
    /// The page or stylesheet that referenced it.
    pub referer: Url,
}

/// The in-memory frontier.
#[derive(Debug, Default)]
pub struct Frontier {
    seen: HashSet<String>,
    visited: HashSet<String>,
    pending: HashMap<String, PendingItem>,
    pages: VecDeque<PageItem>,
    assets: VecDeque<AssetItem>,
    resumed: Vec<PendingItem>,
    seed: Option<Url>,
    page_offers: usize,
}

impl Frontier {
    /// An empty frontier.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Offer a page. Returns false when the key has already been seen.
    pub fn offer_page(&mut self, key: impl Into<String>, url: Url, depth: usize) -> bool {
        let key = key.into();
        if !self.seen.insert(key.clone()) {
            return false;
        }
        self.pending.insert(
            key.clone(),
            PendingItem::Page {
                url: url.to_string(),
                depth,
            },
        );
        self.pages.push_back(PageItem { key, url, depth });
        self.page_offers += 1;
        true
    }

    /// Record a page discovered over the budget without queueing it. The state file keeps it for a
    /// later run with a larger `--max-pages`; the current run writes a local link but never fetches it.
    pub fn reserve_page(&mut self, key: impl Into<String>, url: Url, depth: usize) -> bool {
        let key = key.into();
        if !self.seen.insert(key.clone()) {
            return false;
        }
        self.pending.insert(
            key,
            PendingItem::Page {
                url: url.to_string(),
                depth,
            },
        );
        true
    }

    /// Offer an asset. Returns false when the key has already been seen.
    pub fn offer_asset(&mut self, key: impl Into<String>, url: Url, referer: Url) -> bool {
        let key = key.into();
        if !self.seen.insert(key.clone()) {
            return false;
        }
        self.pending.insert(
            key.clone(),
            PendingItem::Asset {
                url: url.to_string(),
                referer: referer.to_string(),
            },
        );
        self.assets.push_back(AssetItem { key, url, referer });
        true
    }

    /// Take the next page, breadth-first.
    pub fn take_page(&mut self) -> Option<PageItem> {
        self.pages.pop_front()
    }

    /// Take the next asset.
    pub fn take_asset(&mut self) -> Option<AssetItem> {
        self.assets.pop_front()
    }

    /// Record that a page was written.
    pub fn mark_page_visited(&mut self, key: &str) {
        self.visited.insert(key.to_string());
        self.pending.remove(key);
    }

    /// Record that a page needs no more work although nothing was written (robots-disallowed).
    pub fn mark_page_done(&mut self, key: &str) {
        self.pending.remove(key);
    }

    /// Record that an asset was written or deliberately skipped.
    pub fn mark_asset_done(&mut self, key: &str) {
        self.pending.remove(key);
    }

    /// Whether a page was written.
    #[must_use]
    pub fn is_visited(&self, key: &str) -> bool {
        self.visited.contains(key)
    }

    /// Whether this key was already offered, as a page or an asset.
    #[must_use]
    pub fn is_seen(&self, key: &str) -> bool {
        self.seen.contains(key)
    }

    /// Whether no page or asset is waiting to be taken.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty() && self.assets.is_empty()
    }

    /// Number of pages written.
    #[must_use]
    pub fn visited_count(&self) -> usize {
        self.visited.len()
    }

    /// Number of pages ever offered, for the page budget.
    #[must_use]
    pub fn page_offers(&self) -> usize {
        self.page_offers
    }

    /// Number of items offered but not finished.
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Items loaded from a previous run, for the cloner to re-offer.
    #[must_use]
    pub fn unfinished(&self) -> &[PendingItem] {
        &self.resumed
    }

    /// Write the visited set and the unfinished frontier atomically.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut visited: Vec<String> = self.visited.iter().cloned().collect();
        visited.sort();
        let mut pending: Vec<PendingItem> = self.pending.values().cloned().collect();
        pending.sort_by_key(pending_key);

        let state = State {
            version: STATE_VERSION,
            seed: self
                .seed
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            visited,
            pending,
        };
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_vec_pretty(&state).map_err(io::Error::other)?;
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, data)?;
        std::fs::rename(temp, path)
    }

    /// Load a previous run's state. A missing file is an empty frontier.
    pub fn load(&mut self, path: &Path) -> Result<(), StateError> {
        let data = match std::fs::read(path) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(source) => return Err(StateError::Io { source }),
        };
        let state: State = serde_json::from_slice(&data).map_err(StateError::Invalid)?;
        if state.version > STATE_VERSION {
            return Err(StateError::FutureVersion(state.version));
        }
        if !state.seed.is_empty() {
            self.seed = Url::parse(&state.seed).ok();
        }
        for visited in state.visited {
            self.visited.insert(visited.clone());
            self.seen.insert(visited);
        }
        self.resumed = state.pending;
        Ok(())
    }

    /// Set the seed recorded in the state file. Useful for diagnostics; the frontier does not use it.
    pub fn set_seed(&mut self, seed: &Url) {
        self.seed = Some(seed.clone());
    }

    /// The seed URL recorded by the last save, when this frontier was loaded from a file.
    #[must_use]
    pub fn seed(&self) -> Option<&Url> {
        self.seed.as_ref()
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct State {
    version: u32,
    #[serde(default)]
    seed: String,
    #[serde(default)]
    visited: Vec<String>,
    #[serde(default)]
    pending: Vec<PendingItem>,
}

const STATE_VERSION: u32 = 1;

/// Why a state file could not be used.
#[derive(Debug, thiserror::Error)]
pub enum StateError {
    /// The file could not be read.
    #[error("could not read the state file: {source}")]
    Io {
        /// The underlying error.
        #[source]
        source: io::Error,
    },
    /// The file was not the JSON this version writes.
    #[error("the state file is not valid: {0}")]
    Invalid(#[source] serde_json::Error),
    /// A newer version wrote the file.
    #[error("the state file was written by version {0}; this build understands version 1")]
    FutureVersion(u32),
}

fn pending_key(item: &PendingItem) -> String {
    match item {
        PendingItem::Page { url, .. } | PendingItem::Asset { url, .. } => url.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(raw: &str) -> Url {
        Url::parse(raw).expect("url")
    }

    #[test]
    fn a_page_is_offered_once() {
        let mut frontier = Frontier::new();
        assert!(frontier.offer_page("a", url("https://example.com/a"), 0));
        assert!(!frontier.offer_page("a", url("https://example.com/a"), 0));
        assert_eq!(frontier.pending_count(), 1);
    }

    #[test]
    fn a_reserved_page_is_pending_but_not_queued() {
        let mut frontier = Frontier::new();
        assert!(frontier.reserve_page("later/index.html", url("https://example.com/later"), 2));
        assert!(frontier.is_empty());
        assert_eq!(frontier.pending_count(), 1);
        assert!(!frontier.reserve_page("later/index.html", url("https://example.com/later"), 2));
    }

    #[test]
    fn an_asset_is_offered_once() {
        let mut frontier = Frontier::new();
        let referer = url("https://example.com/");
        assert!(frontier.offer_asset("a.css", url("https://example.com/a.css"), referer.clone()));
        assert!(!frontier.offer_asset("a.css", url("https://example.com/a.css"), referer));
    }

    #[test]
    fn a_visited_page_is_pending_no_more() {
        let mut frontier = Frontier::new();
        frontier.offer_page("a", url("https://example.com/a"), 0);
        frontier.mark_page_visited("a");
        assert!(frontier.is_visited("a"));
        assert_eq!(frontier.pending_count(), 0);
    }

    #[test]
    fn a_failed_page_stays_pending() {
        let mut frontier = Frontier::new();
        frontier.offer_page("a", url("https://example.com/a"), 0);
        let _ = frontier.take_page();
        assert_eq!(frontier.pending_count(), 1);
    }

    #[test]
    fn a_robots_skipped_page_is_done_not_pending() {
        let mut frontier = Frontier::new();
        frontier.offer_page("a", url("https://example.com/a"), 0);
        frontier.mark_page_done("a");
        assert_eq!(frontier.pending_count(), 0);
    }

    #[test]
    fn state_round_trips_pages_and_assets() {
        let root = std::env::temp_dir().join(format!(
            "ferret-frontier-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let path = root.join("state.json");

        let mut frontier = Frontier::new();
        frontier.offer_page("index.html", url("https://example.com/"), 0);
        frontier.mark_page_visited("index.html");
        frontier.offer_page("docs/index.html", url("https://example.com/docs"), 1);
        frontier.offer_asset(
            "_ferret/example.com/a.css",
            url("https://example.com/a.css"),
            url("https://example.com/"),
        );
        frontier.save(&path).expect("save");

        let mut loaded = Frontier::new();
        loaded.load(&path).expect("load");
        assert!(loaded.is_visited("index.html"));
        assert_eq!(loaded.pending_count(), 0);
        assert_eq!(loaded.unfinished().len(), 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_corrupt_state_file_is_an_error() {
        let path = std::env::temp_dir().join(format!(
            "ferret-frontier-corrupt-{}.json",
            std::process::id()
        ));
        std::fs::write(&path, b"not json").expect("write");
        let mut frontier = Frontier::new();
        assert!(matches!(frontier.load(&path), Err(StateError::Invalid(_))));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_future_version_does_not_resume() {
        let path = std::env::temp_dir().join(format!(
            "ferret-frontier-future-{}.json",
            std::process::id()
        ));
        std::fs::write(&path, br#"{"version":2,"visited":[],"pending":[]}"#).expect("write");
        let mut frontier = Frontier::new();
        assert!(matches!(
            frontier.load(&path),
            Err(StateError::FutureVersion(2))
        ));
        let _ = std::fs::remove_file(path);
    }
}
