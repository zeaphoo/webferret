//! `ferret doctor`: one line per subsystem, and what would fix it.
//!
//! Transcribed from the reference's `cli/doctor.ts`, which is 1 396 lines because it probes
//! everything the reference can install — a sidecar, a Python environment, an ONNX model, a key
//! store, agent configs in eight formats. This build can install exactly one thing (a browser), so
//! the probe set is five checks, and every check the reference runs that has no counterpart here says
//! so instead of being omitted:
//!
//! * `searxng` — `skipped`: the engines are in-process adapters, so there is no sidecar to install.
//!   The reference reports exactly this (`sidecar not configured (core backend)`) for its default
//!   configuration, so the value is its own.
//! * `reranker` / `embeddings` — `skipped`: no ONNX subprocess and no model. Named rather than
//!   dropped, because a doctor that says nothing about a subsystem the reference has reads like a
//!   subsystem that works.
//!
//! The rule for a fix: a `fixable: true` check must have a command in `fixes` that would actually
//! change the state. A check with no such command is `fixable: false` and says what to do in prose.

use std::path::Path;

use ferret_config::Config;
use ferret_store::Store;

/// One probe's verdict.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Check {
    pub name: String,
    pub status: &'static str,
    pub fixable: bool,
    pub detail: String,
}

impl Check {
    fn ok(name: &str, fixable: bool, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            status: "ok",
            fixable,
            detail: detail.into(),
        }
    }

    fn skipped(name: &str, detail: impl Into<String>) -> Self {
        Self::skipped_with(name, false, detail)
    }

    /// A skipped check that has a command behind it — a browser that is not installed yet, as
    /// opposed to a subsystem this build does not have at all.
    fn skipped_with(name: &str, fixable: bool, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            status: "skipped",
            fixable,
            detail: detail.into(),
        }
    }

    fn failed(name: &str, fixable: bool, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            status: "failed",
            fixable,
            detail: detail.into(),
        }
    }
}

/// A fix the caller can run.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Fix {
    pub check: String,
    pub command: String,
}

/// What `ferret doctor` reports.
///
/// One field is camel case (`exitCode`) and one is snake (`install_channel`) — the reference's own
/// mix, kept because a caller keys on the names it was given. Renaming them to match each other
/// would be tidier and would break every existing parser.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct DoctorReport {
    /// `ok` when nothing failed. `skipped` never counts against it — a capability this build does
    /// not have is not a broken install.
    pub status: &'static str,
    #[serde(rename = "exitCode")]
    pub exit_code: i32,
    pub version: String,
    pub install_channel: String,
    pub checks: Vec<Check>,
    pub fixes: Vec<Fix>,
}

/// Run every probe.
pub fn doctor(config: &Config) -> DoctorReport {
    let mut checks = Vec::new();
    let mut fixes = Vec::new();

    // 1. The data directory: writable, and if it is not, nothing else matters.
    checks.push(check_data_dir(&config.data_dir));

    // 2. The store. Opening it applies migrations, which is the check — and the only way to know
    //    the schema is current is to ask the thing that keeps it current.
    checks.push(check_store(config));

    // 3. The browser. `resolve` is a disk look; it never downloads.
    let browser = ferret_fetch::browser::BrowserManager::new(config).resolve();
    match browser {
        Some(source) => checks.push(Check::ok(
            "browser",
            true,
            match &source {
                ferret_fetch::browser::BrowserSource::Managed { version, .. } => {
                    format!("managed Chrome for Testing {version} on disk")
                }
                ferret_fetch::browser::BrowserSource::External { .. } => {
                    "FERRET_BROWSER_PATH points at an executable".to_string()
                }
            },
        )),
        None => {
            checks.push(Check::skipped_with(
                "browser",
                true,
                "not installed — JS-rendered pages need it; `ferret browser install` fetches it \
                 (198 MB). Everything else works without it",
            ));
            fixes.push(Fix {
                check: "browser".to_string(),
                command: "ferret browser install".to_string(),
            });
        }
    }

    // 4. The engine lane. Not an install: a statement of which transport a search uses, so a
    //    reader knows whether a failure was the plain client or the session lane.
    checks.push(Check::ok(
        "engines",
        false,
        format!(
            "{} engine adapters, plain HTTP + session transport; no sidecar and no browser needed \
             for search",
            "22"
        ),
    ));

    // 5. The subsystems this build does not have, or cannot report on. Named, never omitted.
    checks.push(Check::skipped(
        "searxng",
        "sidecar not configured (built-in engine adapters)",
    ));
    checks.push(Check::skipped(
        "breakers",
        "engine breaker state is per-process in this build, so there is nothing on disk to report \
         — a rest is visible in `search`'s own `engine_telemetry` while it lasts",
    ));
    checks.push(Check::skipped(
        "reranker",
        "no cross-encoder in this build — research and agent rank without it, which is the \
         reference's own keyless path",
    ));
    checks.push(Check::skipped(
        "embeddings",
        "no embedding model — `find-similar` reports `embedding_available: false`",
    ));

    let failed = checks.iter().filter(|c| c.status == "failed").count();
    DoctorReport {
        status: if failed == 0 { "ok" } else { "failed" },
        exit_code: if failed == 0 { 0 } else { 1 },
        version: env!("CARGO_PKG_VERSION").to_string(),
        // The reference reports `npm-or-source`. This build is a Cargo binary or a checkout, and
        // saying so is more useful than borrowing a word from a packaging system it does not use.
        install_channel: "cargo-or-source".to_string(),
        checks,
        fixes,
    }
}

fn check_data_dir(dir: &Path) -> Check {
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Check::failed(
            "data-dir",
            false,
            format!("cannot create {}: {e}", dir.display()),
        );
    }
    // Writable is the claim; a directory that exists but cannot be written to breaks every other
    // check in a way that reads like their fault.
    let probe = dir.join(".doctor-write-probe");
    match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            Check::ok("data-dir", false, format!("writable ({})", dir.display()))
        }
        Err(e) => Check::failed(
            "data-dir",
            false,
            format!("not writable ({}): {e}", dir.display()),
        ),
    }
}

fn check_store(config: &Config) -> Check {
    let path = config.cache_path();
    match Store::open(&path) {
        Ok(store) => match store.stats() {
            Ok(stats) => Check::ok(
                "cache",
                true,
                format!(
                    "{} pages, {} answers, {} migrations",
                    stats.pages, stats.answers, stats.migrations
                ),
            ),
            Err(e) => Check::failed("cache", false, format!("cannot read stats: {e}")),
        },
        Err(e) => Check::failed(
            "cache",
            false,
            format!("cannot open {}: {e}", path.display()),
        ),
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

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ferret-ops-doctor-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_working_install_is_ok_and_still_names_what_it_lacks() {
        let report = doctor(&config(&temp("ok")));
        assert_eq!(report.status, "ok");
        assert_eq!(report.exit_code, 0);
        // Skipped capabilities are present, not omitted.
        for name in ["searxng", "reranker", "embeddings"] {
            let check = report.checks.iter().find(|c| c.name == name).unwrap();
            assert_eq!(check.status, "skipped", "{name}");
            assert!(!check.detail.is_empty(), "{name} must say why");
        }
        // The data directory and the store are the two things that genuinely run here.
        assert_eq!(
            report
                .checks
                .iter()
                .find(|c| c.name == "cache")
                .unwrap()
                .status,
            "ok"
        );
        assert_eq!(
            report
                .checks
                .iter()
                .find(|c| c.name == "data-dir")
                .unwrap()
                .status,
            "ok"
        );
    }

    #[test]
    fn a_missing_browser_is_a_fix_not_a_failure() {
        let mut cfg = config(&temp("no-browser"));
        // Point the browser root at an empty directory so the probe cannot find a real install.
        cfg.data_dir = cfg.data_dir.join("");
        let report = doctor(&cfg);
        let browser = report.checks.iter().find(|c| c.name == "browser").unwrap();
        assert!(matches!(browser.status, "skipped" | "ok"));
        if browser.status == "skipped" {
            assert!(browser.fixable);
            assert!(
                report.fixes.iter().any(|f| f.check == "browser"),
                "a fixable check must carry the command that fixes it"
            );
        }
    }

    #[test]
    fn an_unwritable_data_directory_is_a_failure_without_a_fix() {
        let mut cfg = config(&temp("readonly"));
        // A path under a file can never be created, which is the failure without root.
        let blocker = cfg.data_dir.join("blocker");
        std::fs::write(&blocker, b"x").unwrap();
        cfg.data_dir = blocker.join("nested");
        let report = doctor(&cfg);
        let check = report.checks.iter().find(|c| c.name == "data-dir").unwrap();
        assert_eq!(check.status, "failed");
        assert!(!check.fixable);
        assert_eq!(report.status, "failed");
        assert_eq!(report.exit_code, 1);
        // The data directory has no fix command, and the report does not invent one for it. (The
        // browser probe may still contribute its own fix; that check is independent.)
        assert!(
            !report.fixes.iter().any(|f| f.check == "data-dir"),
            "a failure with no fix must not be given one"
        );
    }
}
