//! `ferret status`: what this install can do, in one bag.
//!
//! The JSON shape is the contract: `{status, version, searxng, reranker, embeddings, cache:{pages,
//! bytes}, agents}`. `status` answers "what is here"; `doctor` answers "is it broken".
//! `docs/spec/status.md` is the written form.
//!
//! # The subsystem states are honest about absence
//!
//! The reference's subsystems each get their own vocabulary rather than the reference's success
//! value:
//!
//! * `searxng: "pending"` — there is no sidecar and no plan for one; the reference also reports
//!   `pending` until its warmup installs it, which is the closest honest value.
//! * `reranker: "missing"` — no cross-encoder is configured, so ranking is fusion and lexical.
//!   `"remote"` when `FERRET_RERANK_API_BASE` names one.
//! * `embeddings: "missing"` — no embedding service is configured, so `find-similar` declares its
//!   vector leg absent. `"remote"` when `FERRET_EMBED_API_BASE` names one.
//!
//! Reporting `ok` for an unconfigured service would make a status bag that reads better than the
//! install.

use std::path::Path;

use ferret_config::Config;

use crate::agents::{ConnectedAgent, home_dir, read_connected_agents};

/// The states this build can report for a subsystem that is absent.
const PENDING: &str = "pending";
const MISSING: &str = "missing";
/// A service the caller configured. Not `ok`: this build did not install it and cannot check it.
const REMOTE: &str = "remote";

/// The status bag, in the reference's field order.
#[derive(Debug, Clone, serde::Serialize)]
pub struct StatusBag {
    pub status: &'static str,
    pub version: String,
    pub searxng: &'static str,
    pub reranker: &'static str,
    pub embeddings: &'static str,
    pub cache: CacheTotals,
    pub agents: Vec<ConnectedAgent>,
}

/// What the cache holds. Pages are rows; bytes are the database file's size on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct CacheTotals {
    pub pages: u64,
    pub bytes: u64,
}

/// Read the cache totals without creating a database.
///
/// A missing file is `{0, 0}`, not an error and not an empty database created as a side effect of
/// asking how big it is: `status` is informational and must not write.
pub fn cache_totals(path: &Path) -> CacheTotals {
    let bytes = std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if bytes == 0 {
        return CacheTotals { pages: 0, bytes: 0 };
    }
    // Opening the store applies migrations, which writes. That is acceptable *here* because the file
    // already exists: a status call on an installed system reads a live cache, and a half-migrated one
    // is what a status command should be willing to touch. The check above is what keeps a fresh
    // install from being handed a database it never asked for.
    let pages = ferret_store::Store::open(path)
        .map(|store| {
            store
                .stats()
                .map(|stats| stats.pages.max(0) as u64)
                .unwrap_or(0)
        })
        .unwrap_or(0);
    CacheTotals { pages, bytes }
}

/// Build the bag. Never fails: a status command that errors has told the caller nothing about the
/// thing it was asked about.
pub fn status(config: &Config) -> StatusBag {
    status_with_home(config, &home_dir())
}

/// The injectable form, so a test can point the agent probe at a fixture tree.
pub fn status_with_home(config: &Config, home: &Path) -> StatusBag {
    StatusBag {
        status: "ok",
        version: env!("CARGO_PKG_VERSION").to_string(),
        // No sidecar, by design: the engines are in-process adapters.
        searxng: PENDING,
        reranker: if configured(&config.rerank_api_base) {
            REMOTE
        } else {
            MISSING
        },
        embeddings: if configured(&config.embed_api_base) {
            REMOTE
        } else {
            MISSING
        },
        cache: cache_totals(&config.cache_path()),
        agents: read_connected_agents(home),
    }
}

/// A base URL is configured when it is set and not blank.
fn configured(base: &Option<String>) -> bool {
    base.as_deref().is_some_and(|base| !base.trim().is_empty())
}

/// The human rendering.
///
/// Written to stderr by the CLI: stdout is the machine channel under `--json`, and a status that
/// interleaved prose with JSON would break the one caller that pipes it.
///
/// Every line names something, including the absences. A subsystem this build cannot have is rendered
/// with `⊘` and its reason, never as a failure and never as a blank.
pub fn format_status(bag: &StatusBag) -> String {
    let mut out = String::new();
    out.push_str(&format!("webferret v{}\n", bag.version));
    out.push_str(&absent_or_ready(
        "Search engine",
        bag.searxng,
        "not installed (built-in engine adapters in use)",
    ));
    out.push_str(&absent_or_ready(
        "ML reranker",
        bag.reranker,
        "not configured (set FERRET_RERANK_API_BASE)",
    ));
    out.push_str(&absent_or_ready(
        "Embeddings",
        bag.embeddings,
        "not configured (set FERRET_EMBED_API_BASE)",
    ));
    out.push_str(&format!(
        "  Cache: {} pages, {}\n",
        bag.cache.pages,
        format_bytes(bag.cache.bytes)
    ));

    out.push_str("\nConnected agents:\n");
    let connected: Vec<&ConnectedAgent> =
        bag.agents.iter().filter(|agent| agent.configured).collect();
    if connected.is_empty() {
        out.push_str(
            "  (none — point your client at `ferret mcp` by hand; `init` is not implemented)\n",
        );
    } else {
        for agent in connected {
            out.push_str(&format!("  ✓ {}\n", agent.display_name));
        }
    }
    out
}

/// `✓` when the subsystem is present, `⊘` with the reason when it is not.
fn absent_or_ready(label: &str, state: &str, absent_reason: &str) -> String {
    if state == "ok" || state == "ready" {
        format!("✓ {label} ready\n")
    } else if state == "remote" {
        format!("✓ {label}: configured remotely\n")
    } else {
        format!("⊘ {label}: {absent_reason}\n")
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let size = bytes as f64;
    if size < KB {
        format!("{bytes} B")
    } else if size < MB {
        format!("{:.1} KB", size / KB)
    } else if size < GB {
        format!("{:.1} MB", size / MB)
    } else {
        format!("{:.1} GB", size / GB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ferret-ops-status-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn config(dir: &Path) -> Config {
        let mut config = Config::load_with(&Default::default(), None).expect("config");
        config.data_dir = dir.to_path_buf();
        config
    }

    fn bag(dir: &Path) -> StatusBag {
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();
        status_with_home(&config(dir), &home)
    }

    #[test]
    fn a_fresh_install_reports_what_it_does_not_have() {
        let dir = scratch("fresh");
        let bag = bag(&dir);
        assert_eq!(bag.status, "ok");
        assert_eq!(bag.cache, CacheTotals { pages: 0, bytes: 0 });
        // Absent subsystems say so, in their own vocabulary.
        assert_eq!(bag.searxng, PENDING);
        assert_eq!(bag.reranker, MISSING);
        assert_eq!(bag.embeddings, MISSING);
        assert!(bag.agents.iter().all(|agent| !agent.configured));
        // And the file was not created by asking.
        assert!(!dir.join("cache.db").exists());
    }

    #[test]
    fn asking_does_not_create_a_database() {
        let dir = scratch("nocreate");
        let config = config(&dir);
        let _ = status(&config);
        assert!(!config.cache_path().exists());
    }

    #[test]
    fn an_existing_cache_is_counted_without_being_replaced() {
        let dir = scratch("counted");
        let config = config(&dir);
        let store = ferret_store::Store::open(&config.cache_path()).expect("store");
        store
            .put_content(&ferret_store::NewContent {
                url: "https://example.com/a".to_string(),
                markdown: Some("body".to_string()),
                ..Default::default()
            })
            .unwrap();
        drop(store);

        let totals = cache_totals(&config.cache_path());
        assert_eq!(totals.pages, 1);
        assert!(totals.bytes > 0, "the file's size is what is reported");
    }

    #[test]
    fn the_rendering_names_the_missing_pieces() {
        let text = format_status(&bag(&scratch("render")));
        assert!(
            text.contains("⊘ ML reranker: not configured (set FERRET_RERANK_API_BASE)"),
            "{text}"
        );
        assert!(
            text.contains("⊘ Embeddings: not configured (set FERRET_EMBED_API_BASE)"),
            "{text}"
        );
        assert!(
            text.contains("⊘ Search engine: not installed (built-in engine adapters in use)"),
            "{text}"
        );
        assert!(text.contains("(none — point your client"), "{text}");
    }

    #[test]
    fn byte_sizes_read_like_sizes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.0 GB");
    }
}
