//! Offline shape-parity check.
//!
//! The gate that makes "parity" a build failure instead of a claim. It reads the
//! captured reference output, pushes it through the Rust types, and fails on any
//! of:
//!
//! 1. a capture that will not deserialize (the type is wrong);
//! 2. a value that changes on the way back out (a rename, a lost field, a
//!    wrongly-narrowed type);
//! 3. a key that exists in one direction and not the other (a presence
//!    condition modelled as unconditional, or the reverse).
//!
//! It needs no network, no browser and no model. See
//! `openspec/specs/core/parity`.
//!
//! Usage:
//!   cargo run -p ferret-parity -- check [--json] [--verbose] [--root <dir>]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use ferret_core::{DIVERGENCES, FetchOutput, SearchOutput};
use serde_json::Value;

mod live;

// ---------------------------------------------------------------- contract

fn run_live(args: &[String]) -> Result<()> {
    let mut opts = live::LiveOptions::default();
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dry-run" => opts.dry_run = true,
            "--repeat" => {
                i += 1;
                opts.repeat = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(1);
            }
            "--limit" => {
                i += 1;
                opts.limit = args.get(i).and_then(|v| v.parse().ok());
            }
            "--only" => {
                i += 1;
                opts.only = args.get(i).map(|v| {
                    v.split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                });
            }
            "--wigolo" => {
                i += 1;
                opts.wigolo = args.get(i).map(PathBuf::from);
            }
            "--ferret" => {
                i += 1;
                opts.ferret = args.get(i).map(PathBuf::from);
            }
            "--out" => {
                i += 1;
                opts.out = args.get(i).map(PathBuf::from);
            }
            "--root" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    root = PathBuf::from(p);
                }
            }
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let summary = live::run(&root, &opts)?;
    if opts.dry_run {
        return Ok(());
    }
    println!(
        "\ndegradation parity: {} fixtures, {} agreed, {} disagreed",
        summary.comparisons.len(),
        summary.comparisons.len() - summary.failures(),
        summary.failures()
    );
    if summary.failures() > 0 {
        std::process::exit(1);
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct Inventory {
    fields: Vec<FieldRow>,
}

#[derive(serde::Deserialize)]
struct FieldRow {
    path: String,
    presence: BTreeMap<String, f64>,
}

// ---------------------------------------------------------------- json compare

/// Deep equality where any two JSON numbers compare numerically.
///
/// `serde_json::Value`'s own `PartialEq` distinguishes `1` from `1.0`, because it
/// keeps integers and floats in separate variants. A `f64` field that arrives as
/// `1` and leaves as `1.0` is the *same* number, and treating it as a difference
/// would make every integer-valued score a false failure. That is the only
/// relaxation: key sets, array lengths and string bytes must match exactly.
fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => x == y || (x.is_nan() && y.is_nan()),
            _ => false,
        },
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| json_eq(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
        }
        _ => a == b,
    }
}

/// Every key path present in a document, with `[]` marking an array traversal.
///
/// This is the presence signal: comparing two sets answers "did the same keys
/// exist" independently of their values, which is the property the contract's
/// conditional-field rule is about.
fn key_paths(value: &Value, prefix: &str, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                out.insert(path.clone());
                key_paths(v, &path, out);
            }
        }
        Value::Array(items) => {
            let path = format!("{prefix}[]");
            for item in items {
                key_paths(item, &path, out);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- exemptions

/// Key paths the check treats as a documented divergence rather than a failure.
///
/// Empty today: none of D-1..D-3 changes the wire shape of a captured response
/// (D-1 is a cache write, D-2 is an error path, D-3 is internal structure). The
/// table exists because the *next* divergence will need it, and because a
/// mechanism that is only added when first needed tends to be added badly.
const PATH_EXEMPTIONS: &[(&str, &str)] = &[];

fn exemption_for(path: &str) -> Option<&'static str> {
    exemption_in(PATH_EXEMPTIONS, path)
}

/// Table-parameterised so the exemption path is testable while the shipped table
/// is still empty. A mechanism that can only be exercised by adding a real
/// divergence would stay untested until the day it matters.
fn exemption_in<'a>(table: &[(&'a str, &'a str)], path: &str) -> Option<&'a str> {
    table.iter().find(|(p, _)| *p == path).map(|(_, id)| *id)
}

/// The report line a caller sees for an exempted mismatch.
fn exemption_note(path: &str, divergence: &str) -> String {
    format!("known divergence: {divergence} — {path}")
}

// ---------------------------------------------------------------- check

struct Failure {
    file: String,
    kind: &'static str,
    detail: String,
}

struct Stats {
    files: usize,
    skipped: usize,
    exempted: usize,
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("live") {
        return run_live(&args[1..]);
    }
    if args.first().map(String::as_str) != Some("check") {
        eprintln!("usage:");
        eprintln!("  parity check [--json] [--verbose] [--root <dir>]");
        eprintln!("  parity live  [--limit N] [--only id,id] [--repeat N] [--dry-run]");
        eprintln!("               [--wigolo <dist/index.js>] [--ferret <bin>] [--out <file>]");
        std::process::exit(2);
    }
    let json_out = args.iter().any(|a| a == "--json");
    let verbose = args.iter().any(|a| a == "--verbose");
    let root = args
        .iter()
        .position(|a| a == "--root")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(Path::parent)
                .expect("workspace root")
                .to_path_buf()
        });

    let inventory = load_inventory(&root)?;

    let mut failures = Vec::new();
    let mut stats = Stats {
        files: 0,
        skipped: 0,
        exempted: 0,
    };

    for tool in [
        "search",
        "fetch",
        "extract",
        "crawl",
        "diff",
        "find-similar",
        "cache",
        "watch",
        "research",
        "agent",
    ] {
        let dir = root.join("parity/golden").join(tool);
        if !dir.is_dir() {
            bail!("missing capture directory {}", dir.display());
        }
        let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
            .with_context(|| format!("read {}", dir.display()))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        entries.sort();

        for path in entries {
            check_file(&path, tool, &inventory, &mut failures, &mut stats, verbose)?;
        }
    }

    if json_out {
        let payload = serde_json::json!({
            "ok": failures.is_empty(),
            "files": stats.files,
            "skipped": stats.skipped,
            "exempted": stats.exempted,
            "failures": failures.iter().map(|f| serde_json::json!({
                "file": f.file,
                "kind": f.kind,
                "detail": f.detail,
            })).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
    } else {
        report(&failures, &stats);
    }

    if failures.is_empty() {
        Ok(())
    } else {
        std::process::exit(1);
    }
}

fn report(failures: &[Failure], stats: &Stats) {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "shape parity: {} files checked, {} skipped, {} exempted, {} failures",
        stats.files,
        stats.skipped,
        stats.exempted,
        failures.len()
    );
    for f in failures {
        let _ = writeln!(out, "\n  {} [{}]\n    {}", f.file, f.kind, f.detail);
    }
    if !failures.is_empty() {
        let _ = writeln!(
            out,
            "\nKnown divergences (not failures): {}",
            DIVERGENCES
                .iter()
                .map(|d| d.id)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    print!("{out}");
}

fn load_inventory(root: &Path) -> Result<Inventory> {
    let path = root.join("contracts/fields.json");
    let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))
}

fn check_file(
    path: &Path,
    tool: &str,
    inventory: &Inventory,
    failures: &mut Vec<Failure>,
    stats: &mut Stats,
    verbose: bool,
) -> Result<()> {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let raw = fs::read_to_string(path).with_context(|| format!("read {name}"))?;
    let rec: Value = serde_json::from_str(&raw).with_context(|| format!("parse {name}"))?;

    let Some(golden) = rec.get("result").filter(|v| !v.is_null()) else {
        stats.skipped += 1;
        return Ok(());
    };
    let id = rec["meta"]["id"].as_str().unwrap_or(&name);
    stats.files += 1;

    // 1. Deserialize. A failure here is a type defect.
    let round_tripped: Value = match tool {
        "search" => match serde_json::from_value::<SearchOutput>(golden.clone()) {
            Ok(v) => serde_json::to_value(&v)?,
            Err(e) => {
                failures.push(Failure {
                    file: id.to_string(),
                    kind: "deserialize",
                    detail: e.to_string(),
                });
                return Ok(());
            }
        },
        "fetch" => match serde_json::from_value::<FetchOutput>(golden.clone()) {
            Ok(v) => serde_json::to_value(&v)?,
            Err(e) => {
                failures.push(Failure {
                    file: id.to_string(),
                    kind: "deserialize",
                    detail: e.to_string(),
                });
                return Ok(());
            }
        },
        "extract" => match serde_json::from_value::<ferret_core::types::extract::ExtractOutput>(
            golden.clone(),
        ) {
            Ok(v) => serde_json::to_value(&v)?,
            Err(e) => {
                failures.push(Failure {
                    file: id.to_string(),
                    kind: "deserialize",
                    detail: e.to_string(),
                });
                return Ok(());
            }
        },
        "crawl" => {
            match serde_json::from_value::<ferret_core::types::crawl::CrawlOutput>(golden.clone()) {
                Ok(v) => serde_json::to_value(&v)?,
                Err(e) => {
                    failures.push(Failure {
                        file: id.to_string(),
                        kind: "deserialize",
                        detail: e.to_string(),
                    });
                    return Ok(());
                }
            }
        }
        "diff" => {
            match serde_json::from_value::<ferret_core::types::diff::DiffOutput>(golden.clone()) {
                Ok(v) => serde_json::to_value(&v)?,
                Err(e) => {
                    failures.push(Failure {
                        file: id.to_string(),
                        kind: "deserialize",
                        detail: e.to_string(),
                    });
                    return Ok(());
                }
            }
        }
        "find-similar" => match serde_json::from_value::<
            ferret_core::types::find_similar::FindSimilarOutput,
        >(golden.clone())
        {
            Ok(v) => serde_json::to_value(&v)?,
            Err(e) => {
                failures.push(Failure {
                    file: id.to_string(),
                    kind: "deserialize",
                    detail: e.to_string(),
                });
                return Ok(());
            }
        },
        "cache" => {
            match serde_json::from_value::<ferret_core::types::cache::CacheOutput>(golden.clone()) {
                Ok(v) => serde_json::to_value(&v)?,
                Err(e) => {
                    failures.push(Failure {
                        file: id.to_string(),
                        kind: "deserialize",
                        detail: e.to_string(),
                    });
                    return Ok(());
                }
            }
        }
        "watch" => {
            match serde_json::from_value::<ferret_core::types::watch::WatchOutput>(golden.clone()) {
                Ok(v) => serde_json::to_value(&v)?,
                Err(e) => {
                    failures.push(Failure {
                        file: id.to_string(),
                        kind: "deserialize",
                        detail: e.to_string(),
                    });
                    return Ok(());
                }
            }
        }
        "research" => match serde_json::from_value::<ferret_core::types::research::ResearchOutput>(
            golden.clone(),
        ) {
            Ok(v) => serde_json::to_value(&v)?,
            Err(e) => {
                failures.push(Failure {
                    file: id.to_string(),
                    kind: "deserialize",
                    detail: e.to_string(),
                });
                return Ok(());
            }
        },
        "agent" => {
            match serde_json::from_value::<ferret_core::types::agent::AgentOutput>(golden.clone()) {
                Ok(v) => serde_json::to_value(&v)?,
                Err(e) => {
                    failures.push(Failure {
                        file: id.to_string(),
                        kind: "deserialize",
                        detail: e.to_string(),
                    });
                    return Ok(());
                }
            }
        }
        other => bail!("unknown tool {other}"),
    };

    // 2. Values must survive the round trip.
    if !json_eq(golden, &round_tripped) {
        for diff in describe_value_diffs(golden, &round_tripped) {
            failures.push(Failure {
                file: id.to_string(),
                kind: "value",
                detail: diff,
            });
        }
    }

    // 3. Key sets must survive. This is the presence condition, checked against
    //    the contract rather than by hand.
    let mut golden_keys = BTreeSet::new();
    key_paths(golden, "", &mut golden_keys);
    let mut rust_keys = BTreeSet::new();
    key_paths(&round_tripped, "", &mut rust_keys);

    let contract_conditional: BTreeSet<&str> = inventory
        .fields
        .iter()
        .filter(|f| f.presence.get(tool).is_some_and(|p| *p < 1.0 - 1e-9))
        .map(|f| f.path.as_str())
        .collect();

    for missing in golden_keys.difference(&rust_keys) {
        if let Some(div) = exemption_for(missing) {
            stats.exempted += 1;
            if verbose {
                println!("  {id}: {}", exemption_note(missing, div));
            }
            continue;
        }
        failures.push(Failure {
            file: id.to_string(),
            kind: "key-lost",
            detail: format!(
                "`{missing}` exists in the capture but the Rust type dropped it{}",
                if contract_conditional.contains(missing.as_str()) {
                    " (contract marks it conditional — check skip_serializing_if)"
                } else {
                    ""
                }
            ),
        });
    }
    for extra in rust_keys.difference(&golden_keys) {
        if let Some(div) = exemption_for(extra) {
            stats.exempted += 1;
            if verbose {
                println!("  {id}: {}", exemption_note(extra, div));
            }
            continue;
        }
        failures.push(Failure {
            file: id.to_string(),
            kind: "key-invented",
            detail: format!(
                "`{extra}` was emitted but is absent from the capture{}",
                if contract_conditional.contains(extra.as_str()) {
                    " (contract marks it conditional — it should be omitted when None)"
                } else {
                    ""
                }
            ),
        });
    }

    Ok(())
}

/// Human-readable value differences, capped so one bad file cannot flood the log.
fn describe_value_diffs(golden: &Value, rust: &Value) -> Vec<String> {
    fn walk(a: &Value, b: &Value, prefix: &str, out: &mut Vec<String>) {
        if out.len() >= 12 {
            return;
        }
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                for (k, xv) in x {
                    let path = if prefix.is_empty() {
                        k.clone()
                    } else {
                        format!("{prefix}.{k}")
                    };
                    match y.get(k) {
                        Some(yv) => walk(xv, yv, &path, out),
                        None => out.push(format!("`{path}` missing from Rust output")),
                    }
                }
            }
            (Value::Array(x), Value::Array(y)) => {
                if x.len() != y.len() {
                    out.push(format!("`{prefix}` length {} -> {}", x.len(), y.len()));
                }
                for (i, (xv, yv)) in x.iter().zip(y).enumerate() {
                    walk(xv, yv, &format!("{prefix}[{i}]"), out);
                }
            }
            _ if !json_eq(a, b) => {
                out.push(format!("`{prefix}` {} -> {}", summarize(a), summarize(b)));
            }
            _ => {}
        }
    }

    fn summarize(v: &Value) -> String {
        let s = v.to_string();
        if s.chars().count() > 60 {
            format!("{}…", s.chars().take(59).collect::<String>())
        } else {
            s
        }
    }

    let mut out = Vec::new();
    walk(golden, rust, "", &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_compare_numerically() {
        assert!(json_eq(&json!(1), &json!(1.0)));
        assert!(json_eq(&json!({"a": 2}), &json!({"a": 2.0})));
        assert!(!json_eq(&json!(1), &json!(2)));
    }

    #[test]
    fn key_sets_must_match_exactly() {
        assert!(!json_eq(&json!({"a": 1}), &json!({"a": 1, "b": 2})));
        assert!(!json_eq(&json!({"a": 1}), &json!({"b": 1})));
    }

    #[test]
    fn array_length_matters() {
        assert!(!json_eq(&json!([1, 2]), &json!([1, 2, 3])));
        assert!(json_eq(&json!([1, 2.0]), &json!([1.0, 2])));
    }

    #[test]
    fn key_paths_collapse_array_elements() {
        let mut out = BTreeSet::new();
        key_paths(
            &json!({"results": [{"url": "a"}, {"url": "b", "score": 1}]}),
            "",
            &mut out,
        );
        let expected: BTreeSet<String> = ["results", "results[].url", "results[].score"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn an_exemption_is_found_by_path() {
        let table: &[(&str, &str)] = &[("images[]", "D-7"), ("fetch.error", "D-2")];
        assert_eq!(exemption_in(table, "images[]"), Some("D-7"));
        assert_eq!(exemption_in(table, "fetch.error"), Some("D-2"));
        assert_eq!(exemption_in(table, "unlisted.path"), None);
    }

    #[test]
    fn an_exemption_names_the_divergence_and_the_path() {
        let note = exemption_note("images[]", "D-7");
        assert!(note.contains("known divergence"), "{note}");
        assert!(note.contains("D-7"), "{note}");
        assert!(note.contains("images[]"), "{note}");
    }

    /// The shipped table is empty today, and that is a fact worth pinning: if an
    /// entry appears, it must also exist in the divergence register.
    #[test]
    fn shipped_exemptions_reference_a_real_divergence() {
        for (path, id) in PATH_EXEMPTIONS {
            assert!(
                ferret_core::find_divergence(id).is_some(),
                "exemption for `{path}` names {id}, which is not in the divergence register"
            );
        }
    }

    #[test]
    fn value_diffs_name_the_path() {
        let diffs = describe_value_diffs(&json!({"a": {"b": 1}}), &json!({"a": {"b": 2}}));
        assert_eq!(diffs.len(), 1);
        assert!(diffs[0].contains("a.b"), "{diffs:?}");
    }
}
