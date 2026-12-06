//! Degradation parity: run both implementations over the same fixtures and
//! compare the fields that can be compared fairly.
//!
//! # What this can and cannot assert
//!
//! Running both binaries at the same moment from the same egress means both face
//! the same walls. What is **asserted**:
//!
//! - `status` — both must agree on whether the pool produced anything.
//! - `reason` — both must agree on why, when it did not.
//! - engine-set containment — the port must not invent engines the reference does
//!   not have.
//!
//! What is **reported, never asserted**:
//!
//! - warning codes per engine. A challenge and a timeout are both honest, and which
//!   one an engine returns depends on timing.
//! - result counts and URL overlap. On a captcha'd egress both sides degrade, and
//!   pinning an overlap number would be measuring the wall, not the port.
//!
//! A run where both say `failed / all_engines_failed` is a **pass**: it is the
//! same behaviour, correctly observed by both.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::Value;

const RUN_TIMEOUT_SECS: u64 = 150;

#[derive(Debug, Deserialize)]
struct Fixtures {
    queries: Vec<Fixture>,
}

#[derive(Debug, Deserialize)]
struct Fixture {
    id: String,
    tier: String,
    query: QueryValue,
    #[serde(default)]
    args: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum QueryValue {
    One(String),
    Many(Vec<String>),
}

impl QueryValue {
    fn first(&self) -> String {
        match self {
            QueryValue::One(s) => s.clone(),
            QueryValue::Many(v) => v.first().cloned().unwrap_or_default(),
        }
    }
}

#[derive(Debug, Default)]
pub struct LiveOptions {
    pub limit: Option<usize>,
    /// Runs per fixture per side. A single sample cannot tell a systematic
    /// difference from a flaky origin: the reference itself returned results on two
    /// of three identical runs of one query, so one sample per fixture is a coin
    /// toss reported as a finding.
    pub repeat: usize,
    pub only: Option<BTreeSet<String>>,
    pub reference: Option<PathBuf>,
    pub ferret: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub dry_run: bool,
}

/// One fixture's comparison.
#[derive(Debug)]
pub struct Comparison {
    pub id: String,
    pub query: String,
    pub reference: Option<Value>,
    pub port: Option<Value>,
    pub errors: Vec<String>,
    /// Runs per side.
    pub repeat: usize,
    /// How many of those runs produced the reference's modal verdict. `repeat`
    /// means stable; anything less means the origin is flaky and the comparison is
    /// weaker than it looks.
    pub reference_agreement: usize,
    pub port_agreement: usize,
}

/// One verdict and how many runs produced it.
struct Bucket {
    status: Option<String>,
    reason: Option<String>,
    count: usize,
    value: Option<Value>,
}

/// The most common `(status, reason)` pair among the runs, and how many runs chose
/// it. Ties go to the first-seen pair so the result is deterministic.
fn modal(runs: &[Option<Value>]) -> (Option<Value>, usize) {
    let mut buckets: Vec<Bucket> = Vec::new();
    for run in runs.iter().flatten() {
        let status = run
            .get("status")
            .and_then(Value::as_str)
            .map(str::to_string);
        let reason = run
            .get("reason")
            .and_then(Value::as_str)
            .map(str::to_string);
        match buckets
            .iter_mut()
            .find(|b| b.status == status && b.reason == reason)
        {
            Some(b) => b.count += 1,
            None => buckets.push(Bucket {
                status,
                reason,
                count: 1,
                value: Some(run.clone()),
            }),
        }
    }
    match buckets.into_iter().max_by_key(|b| b.count) {
        Some(b) => (b.value, b.count),
        None => (None, 0),
    }
}

impl Comparison {
    fn field(&self, side: &Option<Value>, key: &str) -> Option<String> {
        side.as_ref()
            .and_then(|v| v.get(key))
            .and_then(|v| v.as_str())
            .map(str::to_string)
    }

    pub fn status(&self) -> (Option<String>, Option<String>) {
        (
            self.field(&self.reference, "status"),
            self.field(&self.port, "status"),
        )
    }

    pub fn reason(&self) -> (Option<String>, Option<String>) {
        (
            self.field(&self.reference, "reason"),
            self.field(&self.port, "reason"),
        )
    }

    /// The engine set a response evidences.
    ///
    /// Telemetry names union `engines_used`: the reference emits telemetry only
    /// when it actually dispatched, so a response can name its contributors
    /// without any per-engine rows. Reading only one of the two fields makes a
    /// cache hit look like a missing engine.
    fn engines_of(&self, side: &Option<Value>) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        if let Some(rows) = side
            .as_ref()
            .and_then(|v| v.get("engine_telemetry"))
            .and_then(|v| v.as_array())
        {
            set.extend(
                rows.iter()
                    .filter_map(|r| r.get("name").and_then(Value::as_str))
                    .map(str::to_string),
            );
        }
        if let Some(used) = side
            .as_ref()
            .and_then(|v| v.get("engines_used"))
            .and_then(|v| v.as_array())
        {
            set.extend(used.iter().filter_map(Value::as_str).map(str::to_string));
        }
        set
    }

    pub fn engines(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        (
            self.engines_of(&self.reference),
            self.engines_of(&self.port),
        )
    }

    fn warning_codes_of(&self, side: &Option<Value>) -> BTreeSet<String> {
        side.as_ref()
            .and_then(|v| v.get("engine_warnings"))
            .and_then(|v| v.as_array())
            .map(|rows| {
                rows.iter()
                    .filter_map(|r| r.get("code").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn warning_codes(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        (
            self.warning_codes_of(&self.reference),
            self.warning_codes_of(&self.port),
        )
    }

    fn urls(&self, side: &Option<Value>) -> Vec<String> {
        side.as_ref()
            .and_then(|v| v.get("results"))
            .and_then(|v| v.as_array())
            .map(|rows| {
                rows.iter()
                    .filter_map(|r| r.get("url").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn result_counts(&self) -> (usize, usize) {
        (
            self.urls(&self.reference).len(),
            self.urls(&self.port).len(),
        )
    }

    /// Jaccard overlap of the two result sets, as a percentage.
    pub fn url_overlap(&self) -> f64 {
        let a: BTreeSet<String> = self.urls(&self.reference).into_iter().collect();
        let b: BTreeSet<String> = self.urls(&self.port).into_iter().collect();
        if a.is_empty() && b.is_empty() {
            return 100.0;
        }
        let inter = a.intersection(&b).count() as f64;
        let union = a.union(&b).count() as f64;
        if union == 0.0 {
            100.0
        } else {
            inter / union * 100.0
        }
    }

    /// The assertions. Empty means the pair agrees where it must.
    pub fn failures(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.errors.is_empty() {
            out.extend(self.errors.iter().cloned());
            return out;
        }
        let (rs, ps) = self.status();
        if rs != ps {
            out.push(format!("status differs: reference={:?} port={:?}", rs, ps));
        }
        let (rr, pr) = self.reason();
        if rr != pr {
            out.push(format!("reason differs: reference={:?} port={:?}", rr, pr));
        }
        let (re, pe) = self.engines();
        let invented: Vec<&String> = pe.difference(&re).collect();
        if !invented.is_empty() {
            out.push(format!(
                "port dispatched engines the reference does not have: {invented:?}"
            ));
        }
        out
    }
}

pub struct Summary {
    pub comparisons: Vec<Comparison>,
    pub reference: String,
    pub ferret: String,
}

impl Summary {
    pub fn failures(&self) -> usize {
        self.comparisons
            .iter()
            .filter(|c| !c.failures().is_empty())
            .count()
    }

    pub fn markdown(&self) -> String {
        let mut md = String::new();
        md.push_str("# Degradation parity — live run\n\n");
        md.push_str(&format!(
            "Generated: {}\n\n",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        ));
        md.push_str(&format!(
            "- reference: `{}`\n- port: `{}`\n",
            self.reference, self.ferret
        ));
        md.push_str(
            "- both sides run with `--force-refresh`: a cache hit is not a "
                .to_string()
                .as_str(),
        );
        md.push_str("degradation result, and this port caches where the reference's one-shot\n");
        md.push_str("  CLI does not (divergence D-4).\n".to_string().as_str());
        md.push_str(&format!("- fixtures: {}\n", self.comparisons.len()));
        md.push_str(&format!(
            "- agreed: {}\n",
            self.comparisons.len() - self.failures()
        ));
        md.push_str(&format!("- disagreed: {}\n\n", self.failures()));

        md.push_str("## Asserted\n\n");
        md.push_str("| id | status | reason | engines | ref stable | port stable | verdict |\n|---|---|---|---|---|---|---|\n");
        for c in &self.comparisons {
            let (rs, ps) = c.status();
            let (rr, pr) = c.reason();
            let (re, pe) = c.engines();
            let verdict = if c.failures().is_empty() {
                "ok"
            } else {
                "**differs**"
            };
            md.push_str(&format!(
                "| {} | `{}` / `{}` | `{}` / `{}` | {} / {} | {}/{} | {}/{} | {} |\n",
                c.id,
                rs.as_deref().unwrap_or("-"),
                ps.as_deref().unwrap_or("-"),
                rr.as_deref().unwrap_or("-"),
                pr.as_deref().unwrap_or("-"),
                re.len(),
                pe.len(),
                c.reference_agreement,
                c.repeat,
                c.port_agreement,
                c.repeat,
                verdict
            ));
        }

        md.push_str("\n## Reported, not asserted\n\n");
        md.push_str(
            "Result counts and URL overlap are informational: on a degraded egress both sides\n\
             are measuring the wall, not the port.\n\n",
        );
        md.push_str("| id | results ref/port | url overlap | warning codes ref | warning codes port |\n|---|---|---|---|---|\n");
        for c in &self.comparisons {
            let (rc, pc) = c.result_counts();
            let (rw, pw) = c.warning_codes();
            md.push_str(&format!(
                "| {} | {} / {} | {:.0}% | {} | {} |\n",
                c.id,
                rc,
                pc,
                c.url_overlap(),
                join_or_dash(&rw),
                join_or_dash(&pw)
            ));
        }

        let diffs: Vec<&Comparison> = self
            .comparisons
            .iter()
            .filter(|c| !c.failures().is_empty())
            .collect();
        if !diffs.is_empty() {
            md.push_str("\n## Differences\n\n");
            for c in diffs {
                md.push_str(&format!("### {} — `{}`\n\n", c.id, c.query));
                for f in c.failures() {
                    md.push_str(&format!("- {f}\n"));
                }
                md.push('\n');
            }
        }
        md
    }
}

fn join_or_dash(set: &BTreeSet<String>) -> String {
    if set.is_empty() {
        "-".to_string()
    } else {
        set.iter().cloned().collect::<Vec<_>>().join(", ")
    }
}

/// Run the comparison.
pub fn run(root: &Path, opts: &LiveOptions) -> Result<Summary> {
    let fixtures: Fixtures = serde_json::from_str(
        &std::fs::read_to_string(root.join("parity/fixtures/queries.json"))
            .context("read parity/fixtures/queries.json")?,
    )
    .context("parse queries.json")?;

    let reference = resolve_reference(root, opts.reference.as_deref())?;
    let ferret = resolve_ferret(root, opts.ferret.as_deref())?;

    // General-vertical, argument-free fast-tier fixtures only: verticals and domain
    // filters are not implemented by the port, so comparing them would report a
    // missing feature as a behavioural difference.
    let selected: Vec<&Fixture> = fixtures
        .queries
        .iter()
        .filter(|f| f.tier == "fast" && f.args.is_empty())
        .filter(|f| opts.only.as_ref().is_none_or(|o| o.contains(&f.id)))
        .take(opts.limit.unwrap_or(usize::MAX))
        .collect();

    if opts.dry_run {
        println!(
            "would run {} fixtures through:\n  reference: {}\n  port     : {}",
            selected.len(),
            reference.display(),
            ferret.display()
        );
        for f in &selected {
            println!("  {}  {}", f.id, f.query.first());
        }
        return Ok(Summary {
            comparisons: Vec::new(),
            reference: reference.display().to_string(),
            ferret: ferret.display().to_string(),
        });
    }

    let repeat = opts.repeat.max(1);
    let mut comparisons = Vec::new();
    for fixture in selected {
        let query = fixture.query.first();
        println!("[{}] {}", fixture.id, query);

        let mut reference_runs = Vec::new();
        let mut port_runs = Vec::new();
        for _ in 0..repeat {
            reference_runs.push(run_json(
                Command::new("node")
                    .arg(&reference)
                    // `--force-refresh` is required: without it the reference answers
                    // from the cache the baseline capture populated, returning an
                    // empty `engine_telemetry` because nothing was dispatched — which
                    // then looks like a behavioural difference and is not one.
                    .args([
                        "search",
                        &query,
                        "--json",
                        "--search-depth=fast",
                        "--force-refresh",
                    ]),
            ));
            // `--force-refresh` for the same reason the reference gets it, and it
            // matters more here: this port caches on the CLI path where the reference's
            // one-shot CLI does not (divergence D-4). Without the flag the second
            // repeat would be answered from storage and its empty `engine_telemetry`
            // would read as "no engine worked".
            port_runs.push(run_json(Command::new(&ferret).args([
                "search",
                &query,
                "--json",
                "--force-refresh",
            ])));
        }

        // Majority verdict: the modal (status, reason) per side, with the agreement
        // count kept so an unstable origin is visible rather than averaged away.
        let (reference, reference_agreement) = modal(&reference_runs);
        let (port, port_agreement) = modal(&port_runs);

        let mut errors = Vec::new();
        if reference.is_none() {
            errors.push("reference produced no parseable JSON".to_string());
        }
        if port.is_none() {
            errors.push("port produced no parseable JSON".to_string());
        }

        comparisons.push(Comparison {
            id: fixture.id.clone(),
            query,
            reference,
            port,
            errors,
            repeat,
            reference_agreement,
            port_agreement,
        });
    }

    let summary = Summary {
        comparisons,
        reference: reference.display().to_string(),
        ferret: ferret.display().to_string(),
    };

    if let Some(out) = &opts.out {
        std::fs::write(out, summary.markdown())
            .with_context(|| format!("write {}", out.display()))?;
        println!("\nwrote {}", out.display());
    }

    Ok(summary)
}

/// Run a command and parse its stdout as JSON, with a hard deadline.
///
/// A hung run must not hang the harness: on a captcha'd egress either binary can
/// sit on a socket far longer than it should, and one stuck fixture would hide the
/// other nineteen results.
fn run_json(cmd: &mut Command) -> Option<Value> {
    use std::io::Read as _;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;

    // Read on a separate thread so a full pipe cannot deadlock the wait loop.
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout.read_to_string(&mut buf);
        buf
    });

    let deadline = Instant::now() + Duration::from_secs(RUN_TIMEOUT_SECS);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                tracing_note("run exceeded its deadline and was killed");
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return None,
        }
    }

    let text = reader.join().ok()?;
    serde_json::from_str(text.trim()).ok()
}

fn tracing_note(msg: &str) {
    // stderr, never stdout: the harness's own stdout is the report.
    eprintln!("note: {msg}");
}

fn resolve_reference(root: &Path, explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return Ok(p.to_path_buf());
    }
    let cached = root.join("parity/reference-entry.txt");
    if let Ok(text) = std::fs::read_to_string(&cached) {
        let path = PathBuf::from(text.trim());
        if path.is_file() {
            return Ok(path);
        }
    }
    bail!(
        "no reference build found. Pass --reference <dist/index.js> or write its path to \
         parity/reference-entry.txt"
    )
}

fn resolve_ferret(root: &Path, explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return Ok(p.to_path_buf());
    }
    for candidate in ["target/debug/ferret", "target/release/ferret"] {
        let path = root.join(candidate);
        if path.is_file() {
            return Ok(path);
        }
    }
    bail!("no ferret binary found. Run `cargo build -p ferret-cli` or pass --ferret <path>")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cmp(reference: Value, port: Value) -> Comparison {
        Comparison {
            id: "x".into(),
            query: "q".into(),
            reference: Some(reference),
            port: Some(port),
            errors: Vec::new(),
            repeat: 1,
            reference_agreement: 1,
            port_agreement: 1,
        }
    }

    fn telemetry(names: &[&str]) -> Value {
        json!(
            names
                .iter()
                .map(|n| json!({ "name": n, "outcome": "ok" }))
                .collect::<Vec<_>>()
        )
    }

    #[test]
    fn agreement_on_status_and_reason_passes_even_when_urls_differ() {
        let c = cmp(
            json!({ "status": "partial", "reason": "some_engines_failed",
                    "engine_telemetry": telemetry(&["bing", "duckduckgo"]),
                    "results": [{"url": "https://a"}] }),
            json!({ "status": "partial", "reason": "some_engines_failed",
                    "engine_telemetry": telemetry(&["bing", "duckduckgo"]),
                    "results": [{"url": "https://b"}] }),
        );
        assert!(c.failures().is_empty(), "{:?}", c.failures());
        assert_eq!(c.url_overlap(), 0.0, "overlap is reported, not asserted");
    }

    #[test]
    fn both_degrading_identically_is_a_pass() {
        let c = cmp(
            json!({ "status": "failed", "reason": "all_engines_failed",
                    "engine_telemetry": telemetry(&["bing", "duckduckgo", "wikipedia"]) }),
            json!({ "status": "failed", "reason": "all_engines_failed",
                    "engine_telemetry": telemetry(&["bing", "duckduckgo", "wikipedia"]) }),
        );
        assert!(c.failures().is_empty());
    }

    #[test]
    fn a_reason_mismatch_fails() {
        let c = cmp(
            json!({ "status": "failed", "reason": "all_engines_failed" }),
            json!({ "status": "failed", "reason": "off_query" }),
        );
        let f = c.failures();
        assert_eq!(f.len(), 1);
        assert!(f[0].contains("reason differs"), "{f:?}");
    }

    #[test]
    fn an_invented_engine_fails() {
        let c = cmp(
            json!({ "status": "ok", "engine_telemetry": telemetry(&["bing"]) }),
            json!({ "status": "ok", "engine_telemetry": telemetry(&["bing", "my-custom-engine"]) }),
        );
        let f = c.failures();
        assert!(f.iter().any(|m| m.contains("my-custom-engine")), "{f:?}");
    }

    #[test]
    fn a_missing_engine_is_reported_but_does_not_fail() {
        let c = cmp(
            json!({ "status": "ok", "engine_telemetry": telemetry(&["bing", "wikipedia"]) }),
            json!({ "status": "ok", "engine_telemetry": telemetry(&["bing"]) }),
        );
        assert!(
            c.failures().is_empty(),
            "containment is asserted, equality is not: the port may have fewer engines"
        );
    }

    #[test]
    fn an_unparseable_side_fails() {
        let mut c = cmp(json!({ "status": "ok" }), json!({ "status": "ok" }));
        c.port = None;
        c.errors.push("port produced no parseable JSON".into());
        assert_eq!(c.failures().len(), 1);
    }

    #[test]
    fn warning_codes_are_compared_but_never_asserted() {
        let c = cmp(
            json!({ "status": "partial", "engine_warnings": [{"code": "error"}] }),
            json!({ "status": "partial", "engine_warnings": [{"code": "timeout"}] }),
        );
        let (rw, pw) = c.warning_codes();
        assert_ne!(rw, pw);
        assert!(
            c.failures().is_empty(),
            "a different honest warning is not a failure"
        );
    }
}
