//! The cache schema is copied, not designed.
//!
//! `specs/core/cache-semantics` requires the cache directory to be
//! interchangeable between the two implementations, which is only true if the
//! table and column names are byte-identical. These tests are the guard:
//!
//! 1. **self-digest** — a local edit to a copied migration fails the build;
//! 2. **reference comparison** — when the reference checkout is present, the
//!    bytes must still match it, so an upstream rename is noticed rather than
//!    silently producing an incompatible cache;
//! 3. **schema contract** — the specific tables and columns the specs name must
//!    exist in the SQL, so a rename breaks a test instead of a user's cache.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations")
}

fn reference_dir() -> Option<PathBuf> {
    // Explicit override first, then the documented dev layout.
    if let Ok(p) = std::env::var("WIGOLO_SOURCE") {
        let p = PathBuf::from(p).join("src/cache/migrations");
        return p.is_dir().then_some(p);
    }
    let home = std::env::var("HOME").ok()?;
    let p = Path::new(&home).join("workspace/wigolo/src/cache/migrations");
    p.is_dir().then_some(p)
}

fn sha256(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn read_digests() -> BTreeMap<String, String> {
    let path = migrations_dir().join("DIGESTS.txt");
    let raw = fs::read_to_string(&path).expect("read DIGESTS.txt");
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let mut parts = l.split_whitespace();
            let digest = parts.next().expect("digest").to_string();
            let name = parts.next().expect("file name").to_string();
            (name, digest)
        })
        .collect()
}

fn sql_files() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(migrations_dir())
        .expect("read migrations dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "sql"))
        .collect();
    v.sort();
    v
}

/// A migration edited in place would make the port's cache subtly incompatible
/// with the reference's while every test still passed. The digest is the guard.
#[test]
fn copied_migrations_match_their_digests() {
    let digests = read_digests();
    assert!(!digests.is_empty(), "DIGESTS.txt is empty");

    let mut problems = Vec::new();
    for path in sql_files() {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let bytes = fs::read(&path).expect("read migration");
        match digests.get(&name) {
            Some(expected) if *expected == sha256(&bytes) => {}
            Some(_) => problems.push(format!("{name}: content differs from DIGESTS.txt")),
            None => problems.push(format!("{name}: not listed in DIGESTS.txt")),
        }
    }
    for name in digests.keys() {
        if !migrations_dir().join(name).is_file() {
            problems.push(format!("{name}: listed in DIGESTS.txt but missing"));
        }
    }

    assert!(
        problems.is_empty(),
        "cache schema drifted:\n  {}\n\nThese files are copied verbatim from the \
         reference. If the copy was intentional, regenerate DIGESTS.txt and add a \
         spec delta in core/cache-semantics.",
        problems.join("\n  ")
    );
}

/// When the reference checkout is available, the stronger check runs: the bytes
/// are still the reference's bytes.
#[test]
fn copied_migrations_match_the_reference_checkout() {
    let Some(reference) = reference_dir() else {
        eprintln!(
            "skipping: no reference checkout found (set WIGOLO_SOURCE to enable). \
             The self-digest test still guards local edits."
        );
        return;
    };

    let mut compared = 0;
    for path in sql_files() {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        // 000 is extracted from db.ts, not a migration file; it is compared
        // separately below.
        if name.starts_with("000-") {
            continue;
        }
        let theirs = reference.join(&name);
        if !theirs.is_file() {
            eprintln!("note: {name} no longer exists in the reference checkout");
            continue;
        }
        let ours = fs::read(&path).expect("read ours");
        let expected = fs::read(&theirs).expect("read theirs");
        assert_eq!(
            sha256(&ours),
            sha256(&expected),
            "{name} no longer matches the reference. Either the reference changed \
             (adopt it and regenerate DIGESTS.txt) or the local copy was edited."
        );
        compared += 1;
    }
    assert!(
        compared > 0,
        "no migrations were compared against the reference"
    );

    // The base schema is the `db.exec()` block in db.ts, not a file. Extract it
    // the same way it was extracted, so the copy cannot drift from its source.
    let db_ts = reference.parent().unwrap().join("db.ts");
    if db_ts.is_file() {
        let src = fs::read_to_string(&db_ts).expect("read db.ts");
        let extracted =
            extract_exec_block(&src).expect("db.ts should contain a db.exec(`...`) block");
        let ours =
            fs::read_to_string(migrations_dir().join("000-base-schema.sql")).expect("read base");
        assert!(
            ours.contains(extracted.trim()),
            "000-base-schema.sql no longer contains the db.ts schema block verbatim"
        );
    }
}

/// Pull the contents of the first `db.exec(\`...\`)` template literal.
fn extract_exec_block(ts: &str) -> Option<&str> {
    let start_marker = "db.exec(`";
    let start = ts.find(start_marker)? + start_marker.len();
    let end = ts[start..].find("`)")? + start;
    Some(&ts[start..end])
}

/// The tables and columns the specs name must exist. A rename here breaks a
/// user's ability to switch binaries, which is the whole point of the rule.
#[test]
fn schema_contract_columns_exist() {
    let mut sql = String::new();
    for path in sql_files() {
        sql.push_str(&fs::read_to_string(&path).expect("read"));
        sql.push('\n');
    }
    let lowered = sql.to_lowercase();

    let required_tables = [
        "url_cache",
        "url_cache_fts",
        "search_cache",
        "domain_routing",
    ];
    for table in required_tables {
        assert!(
            lowered.contains(&format!("create table if not exists {table}"))
                || lowered.contains(&format!("create virtual table if not exists {table}")),
            "table `{table}` is named by specs/core/cache-semantics but is not in the copied schema"
        );
    }

    // Columns the cache-semantics spec reasons about explicitly.
    let required_columns: &[(&str, &str)] = &[
        ("url_cache", "markdown"),
        ("url_cache", "normalized_url"),
        ("url_cache", "content_hash"),
        ("url_cache", "fetch_method"),
        ("url_cache", "fetched_at"),
        ("url_cache", "expires_at"),
        ("search_cache", "query_hash"),
        ("search_cache", "results"),
        ("search_cache", "engines_used"),
        ("search_cache", "searched_at"),
    ];
    for (table, column) in required_columns {
        let table_block = table_block(&lowered, table)
            .unwrap_or_else(|| panic!("table `{table}` not found in the schema"));
        assert!(
            table_block.contains(column),
            "column `{table}.{column}` is named by specs/core/cache-semantics but is not in the copied schema"
        );
    }
}

/// Rough block extraction: from `create table ... <name> (` to the closing `);`.
fn table_block(sql: &str, table: &str) -> Option<String> {
    let needle = format!("{table} (");
    let start = sql.find(&needle)?;
    let end = sql[start..].find(");")? + start;
    Some(sql[start..end].to_string())
}
