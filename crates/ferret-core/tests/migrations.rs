//! The cache schema is copied, not designed.
//!
//! `specs/core/cache-semantics` requires the cache directory to be
//! interchangeable between the two implementations, which is only true if the
//! table and column names are byte-identical. These tests are the guard:
//!
//! 1. **self-digest** — a local edit to a copied migration fails the build;
//! 2. **schema contract** — the specific tables and columns the specs name must
//!    exist in the SQL, so a rename breaks a test instead of a user's cache.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations")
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
