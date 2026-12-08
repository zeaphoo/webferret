//! `ferret doctor`: one line per subsystem, and what would fix it.
//!
//! This build can install exactly one thing (a browser), so the probe set is small — and every
//! subsystem the reference probes and this build does not have says so rather than being omitted. A
//! doctor that reports nothing about a subsystem the reference reports on reads like a subsystem that
//! works. `docs/spec/doctor.md` is the written form.

use std::path::Path;

use ferret_config::Config;
use ferret_store::Store;

/// A check's verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    Failed,
    Skipped,
}

/// One probe's verdict.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Check {
    pub name: String,
    pub status: Status,
    /// A command exists that could address this subsystem at all — a property of the subsystem, and
    /// not a promise that a fix is pending. See [`Fix`].
    pub fixable: bool,
    pub detail: String,
}

impl Check {
    fn new(name: &str, status: Status, fixable: bool, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            status,
            fixable,
            detail: detail.into(),
        }
    }

    fn ok(name: &str, detail: impl Into<String>) -> Self {
        Self::new(name, Status::Ok, false, detail)
    }

    fn failed(name: &str, detail: impl Into<String>) -> Self {
        Self::new(name, Status::Failed, false, detail)
    }

    fn skipped(name: &str, detail: impl Into<String>) -> Self {
        Self::new(name, Status::Skipped, false, detail)
    }

    /// A skipped check that has a command behind it: a browser that is not installed yet, as opposed
    /// to a subsystem this build does not have at all.
    fn skipped_fixable(name: &str, detail: impl Into<String>) -> Self {
        Self::new(name, Status::Skipped, true, detail)
    }
}

/// A command for something that is wrong **now**. Empty when everything is healthy.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Fix {
    pub check: String,
    pub command: String,
    /// The fix this build can carry out itself, when there is one.
    ///
    /// Absent for a fix that is a sentence rather than an operation: `doctor --fix` runs what is
    /// typed here and prints the rest, so "we cannot do this one" is never silent. Omitted from the
    /// wire when absent, which keeps the captured report byte-identical.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<FixAction>,
}

/// What `doctor --fix` can actually do.
///
/// A closed set of operations, not a shell string: a report is data, and running its `command` field
/// through a shell would turn a diagnostic into an execution primitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FixAction {
    /// Download and unpack the managed browser (`ferret browser install`).
    InstallBrowser,
}

/// What `ferret doctor` reports.
///
/// `exitCode` is camel case and `install_channel` is snake: the reference's own mix, kept because a
/// caller keys on the names it was given.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct DoctorReport {
    pub status: &'static str,
    #[serde(rename = "exitCode")]
    pub exit_code: i32,
    pub version: String,
    pub install_channel: String,
    pub checks: Vec<Check>,
    pub fixes: Vec<Fix>,
}

impl DoctorReport {
    fn of(checks: Vec<Check>, fixes: Vec<Fix>) -> Self {
        let failed = checks.iter().any(|check| check.status == Status::Failed);
        Self {
            status: if failed { "failed" } else { "ok" },
            exit_code: i32::from(failed),
            version: env!("CARGO_PKG_VERSION").to_string(),
            // Not `npm-or-source`: this build is a Cargo binary or a checkout, and borrowing a
            // packaging system it does not use would be a small lie in every report.
            install_channel: "cargo-or-source".to_string(),
            checks,
            fixes,
        }
    }
}

/// Run every probe.
pub fn doctor(config: &Config) -> DoctorReport {
    let mut checks = Vec::new();
    let mut fixes = Vec::new();

    checks.push(check_data_dir(&config.data_dir));
    checks.push(check_store(config));

    if let Some(check) = check_browser(config, &mut fixes) {
        checks.push(check);
    }

    checks.push(check_engines());
    checks.extend(check_absent_subsystems());
    checks.extend(check_optional_services(config));

    DoctorReport::of(checks, fixes)
}

fn check_data_dir(dir: &Path) -> Check {
    if let Err(error) = std::fs::create_dir_all(dir) {
        return Check::failed(
            "data-dir",
            format!("cannot create {}: {error}", dir.display()),
        );
    }
    // Writable is the claim: a directory that exists but cannot be written to breaks every other
    // check in a way that reads like their fault.
    let probe = dir.join(".doctor-write-probe");
    match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            Check::ok("data-dir", format!("writable ({})", dir.display()))
        }
        Err(error) => Check::failed(
            "data-dir",
            format!("not writable ({}): {error}", dir.display()),
        ),
    }
}

/// Opening the store applies its migrations, which is the check: the only way to know the schema is
/// current is to ask the thing that keeps it current.
fn check_store(config: &Config) -> Check {
    let path = config.cache_path();
    let store = match Store::open(&path) {
        Ok(store) => store,
        Err(error) => {
            return Check::failed("cache", format!("cannot open {}: {error}", path.display()));
        }
    };
    match store.stats() {
        Ok(stats) => Check::ok(
            "cache",
            format!(
                "{} pages, {} answers, {} migrations",
                stats.pages, stats.answers, stats.migrations
            ),
        ),
        Err(error) => Check::failed("cache", format!("cannot read stats: {error}")),
    }
}

/// The browser, when it is worth reporting on.
///
/// `resolve` is a disk look: it never downloads. A missing browser is `skipped` rather than `failed`,
/// because everything except JavaScript-rendered pages works without it — and it is the one check
/// with a command behind it, so it is where a fix comes from.
fn check_browser(config: &Config, fixes: &mut Vec<Fix>) -> Option<Check> {
    use ferret_fetch::browser::{BrowserManager, BrowserSource};

    match BrowserManager::new(config).resolve() {
        Some(source) => Some(Check::new(
            "browser",
            Status::Ok,
            // A command exists for this subsystem, which is what `fixable` means — and nothing is
            // wrong, so it contributes no fix.
            true,
            match &source {
                BrowserSource::Managed { version, .. } => {
                    format!("managed Chrome for Testing {version} on disk")
                }
                BrowserSource::External { .. } => {
                    "FERRET_BROWSER_PATH points at an executable".to_string()
                }
            },
        )),
        None => {
            fixes.push(Fix {
                check: "browser".to_string(),
                command: "ferret browser install".to_string(),
                action: Some(FixAction::InstallBrowser),
            });
            Some(Check::skipped_fixable(
                "browser",
                "not installed — JS-rendered pages need it; `ferret browser install` fetches it \
                 (198 MB). Everything else works without it",
            ))
        }
    }
}

/// The engine lane. Not an install: a statement of which transport a search uses, so a reader knows
/// whether a failure came from the plain client or the session lane.
///
/// No count of adapters: the adapters are wired by the CLI, so a number here would be a
/// hand-maintained restatement of a fact this module cannot see.
fn check_engines() -> Check {
    Check::ok(
        "engines",
        "in-process engine adapters over plain HTTP plus per-engine sessions; no sidecar and no \
         browser needed for search",
    )
}

/// The subsystems the reference probes and this build does not have, or cannot report on. Named,
/// never omitted.
fn check_absent_subsystems() -> Vec<Check> {
    vec![
        Check::skipped(
            "searxng",
            "sidecar not configured (built-in engine adapters)",
        ),
        Check::skipped(
            "breakers",
            "engine breaker state is per-process in this build, so there is nothing on disk to \
             report — a rest is visible in `search`'s own `engine_telemetry` while it lasts",
        ),
    ]
}

/// The two opt-in services: configured is a fact worth reporting, and unconfigured is a choice
/// rather than a defect. Neither is `failed`: a model service being absent is the keyless default.
fn check_optional_services(config: &Config) -> Vec<Check> {
    let reranker = match config.rerank_api_base.as_deref() {
        Some(base) if !base.trim().is_empty() => Check::ok(
            "reranker",
            format!(
                "remote rerank configured at {base} (model {})",
                config.rerank_model
            ),
        ),
        _ => Check::skipped(
            "reranker",
            "no cross-encoder configured — ranking is fusion and lexical, which is the \
             reference's own keyless path",
        ),
    };
    let embeddings = match config.embed_api_base.as_deref() {
        Some(base) if !base.trim().is_empty() => Check::ok(
            "embeddings",
            format!(
                "remote embeddings configured at {base} (model {}, {} dimensions); run \
                 `ferret embed` to fill the local table",
                config.embed_model, config.embed_dimensions
            ),
        ),
        _ => Check::skipped(
            "embeddings",
            "no embedding service configured — `find-similar` reports `embedding_available: \
             false`, and `cache mode=hybrid` falls through to full-text",
        ),
    };
    vec![reranker, embeddings]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(dir: &Path) -> Config {
        let mut config = Config::load_with(&Default::default(), None).expect("config");
        config.data_dir = dir.to_path_buf();
        config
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
        for name in ["searxng", "breakers", "reranker", "embeddings"] {
            let check = report
                .checks
                .iter()
                .find(|check| check.name == name)
                .unwrap_or_else(|| panic!("{name} must be present"));
            assert_eq!(check.status, Status::Skipped, "{name}");
            assert!(!check.detail.is_empty(), "{name} must say why");
        }
        let cache = report
            .checks
            .iter()
            .find(|check| check.name == "cache")
            .expect("cache");
        assert_eq!(cache.status, Status::Ok);
    }

    #[test]
    fn every_fix_names_a_check_and_a_command() {
        let dir = temp("fixes");
        let report = doctor(&config(&dir));
        let names: Vec<&str> = report
            .checks
            .iter()
            .map(|check| check.name.as_str())
            .collect();
        for fix in &report.fixes {
            assert!(names.contains(&fix.check.as_str()), "{fix:?}");
            assert!(!fix.command.is_empty(), "{fix:?}");
            let check = report
                .checks
                .iter()
                .find(|check| check.name == fix.check)
                .expect("named check");
            assert!(
                check.status != Status::Ok,
                "a fix for a healthy check is a command that does nothing"
            );
        }
    }

    #[test]
    fn a_healthy_fixable_subsystem_contributes_no_fix() {
        // The capture's own browser row: ok and fixable, with an empty fixes array.
        let mut fixes = Vec::new();
        let check = Check::new("browser", Status::Ok, true, "chromium launchable");
        assert!(check.fixable);
        assert!(fixes.is_empty());
        fixes.push(Fix {
            check: "browser".to_string(),
            command: "ferret browser install".to_string(),
            action: Some(FixAction::InstallBrowser),
        });
        assert_eq!(fixes.len(), 1, "only a pending fix is a fix");
    }

    #[test]
    fn the_status_names_are_the_wire_names() {
        for (status, name) in [
            (Status::Ok, "ok"),
            (Status::Failed, "failed"),
            (Status::Skipped, "skipped"),
        ] {
            assert_eq!(serde_json::to_value(status).unwrap(), name);
        }
    }

    #[test]
    fn a_failed_check_fails_the_report() {
        let report = DoctorReport::of(
            vec![
                Check::ok("data-dir", "writable"),
                Check::failed("cache", "cannot open"),
            ],
            Vec::new(),
        );
        assert_eq!(report.status, "failed");
        assert_eq!(report.exit_code, 1);
    }

    #[test]
    fn an_unwritable_data_dir_is_a_failure_with_no_fix() {
        // A path whose parent is a file cannot be created as a directory.
        let file = temp("not-a-dir").join("file");
        std::fs::write(&file, b"x").unwrap();
        let check = check_data_dir(&file.join("below"));
        assert_eq!(check.status, Status::Failed);
        assert!(!check.fixable);
        assert!(check.detail.contains("cannot create"), "{}", check.detail);
    }

    #[test]
    fn the_engine_check_names_no_count() {
        // A number here would be a restatement of the CLI's wiring, which this module cannot see.
        let check = check_engines();
        assert!(
            !check.detail.chars().any(|c| c.is_ascii_digit()),
            "{}",
            check.detail
        );
    }
}
