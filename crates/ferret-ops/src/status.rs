//! `ferret status`: what this install can do, in one bag.
//!
//! Transcribed from the reference's `cli/status.ts` and `cli/tui/status-format.ts`. The JSON shape is
//! the contract: `{status, version, searxng, reranker, embeddings, cache:{pages,bytes}, agents}`.
//!
//! # The subsystem states are honest about absence
//!
//! Three of the reference's subsystems do not exist here, and each says so in its own vocabulary
//! rather than reporting the reference's success value:
//!
//! * `searxng: "pending"` — there is no sidecar and no plan for one; the reference also reports
//!   `pending` until `warmup` installs it, which is the closest honest value.
//! * `reranker: "missing"` — no ONNX subprocess (see `m7-research` and `m8-agent`: ranking falls
//!   back the way the reference does without it).
//! * `embeddings: "missing"` — `find-similar`'s embedding leg is declared absent (`m5a`).
//!
//! Reporting `ok` for any of them would make a status bag that reads better than the install.

use std::path::Path;

use ferret_config::Config;

use crate::agents::{ConnectedAgent, home_dir, read_connected_agents};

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
/// asking how big it is. `status` is informational; it must not write.
pub fn cache_totals(path: &Path) -> CacheTotals {
    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if bytes == 0 {
        return CacheTotals { pages: 0, bytes: 0 };
    }
    // Opening the store applies migrations, which writes. That is acceptable here because the
    // file already exists — a status call on an installed system is reading a live cache, and a
    // half-migrated one is exactly what a status command should be willing to touch. The guard
    // above is what keeps a *fresh* install from being given a database as a side effect.
    let pages = ferret_store::Store::open(path)
        .map(|store| store.stats().map(|s| s.pages.max(0) as u64).unwrap_or(0))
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
        searxng: "pending",
        // No cross-encoder: see `ferret_research::rank` and `ferret_agent::execute`.
        reranker: "missing",
        // No embedding model: `find-similar` says `embedding_available: false`.
        embeddings: "missing",
        cache: cache_totals(&config.cache_path()),
        agents: read_connected_agents(home),
    }
}

/// The human rendering, in the reference's own words where the subsystem exists.
///
/// Written to stderr by the CLI: stdout is the machine channel under `--json`, and a status that
/// interleaved prose with JSON would break the one caller that pipes it.
pub fn format_status(bag: &StatusBag) -> String {
    let mut out = String::new();
    out.push_str(&format!("webferret v{}\n", bag.version));
    match bag.searxng {
        "ready" => out.push_str("✓ Search engine ready (not running — starts on demand)\n"),
        "failed" => out.push_str("✗ Search engine: failed (see `ferret doctor`)\n"),
        _ => out.push_str("⊘ Search engine: not installed (built-in engine adapters in use)\n"),
    }
    out.push_str(&mark("ML reranker", bag.reranker));
    out.push_str(&mark("Embeddings", bag.embeddings));
    out.push_str(&format!(
        "  Cache: {} pages, {}\n",
        bag.cache.pages,
        format_bytes(bag.cache.bytes)
    ));
    out.push_str("\nConnected agents:\n");
    let connected: Vec<&ConnectedAgent> = bag.agents.iter().filter(|a| a.configured).collect();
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

fn mark(label: &str, state: &str) -> String {
    if state == "ok" {
        format!("✓ {label} installed\n")
    } else {
        format!("⊘ {label} not installed\n")
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.1} GB", b / GB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(dir: &Path) -> Config {
        let mut cfg = Config::load_with(&Default::default(), None).expect("config");
        cfg.data_dir = dir.to_path_buf();
        cfg
    }

    #[test]
    fn a_fresh_install_reports_what_it_does_not_have() {
        let dir = std::env::temp_dir().join("ferret-ops-status-fresh");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();

        let bag = status_with_home(&config(&dir), &home);
        assert_eq!(bag.status, "ok");
        assert_eq!(bag.cache, CacheTotals { pages: 0, bytes: 0 });
        // Absent subsystems say so, in their own vocabulary.
        assert_eq!(bag.searxng, "pending");
        assert_eq!(bag.reranker, "missing");
        assert_eq!(bag.embeddings, "missing");
        assert!(bag.agents.iter().all(|a| !a.configured));
        // And the file was not created by asking.
        assert!(!dir.join("cache.db").exists());
    }

    #[test]
    fn asking_does_not_create_a_database() {
        let dir = std::env::temp_dir().join("ferret-ops-status-nocreate");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = config(&dir);
        let _ = status(&cfg);
        assert!(!cfg.cache_path().exists());
    }

    #[test]
    fn the_rendering_names_the_missing_pieces() {
        let dir = std::env::temp_dir().join("ferret-ops-status-render");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bag = status_with_config_and_home(&dir);
        let text = format_status(&bag);
        assert!(text.contains("⊘ ML reranker not installed"), "{text}");
        assert!(text.contains("(none — point your client"), "{text}");
    }

    fn status_with_config_and_home(dir: &Path) -> StatusBag {
        let home = dir.join("home2");
        std::fs::create_dir_all(&home).unwrap();
        status_with_home(&config(dir), &home)
    }

    #[test]
    fn byte_sizes_read_like_sizes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }
}
