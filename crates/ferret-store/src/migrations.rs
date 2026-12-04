//! The migration registry.
//!
//! # The mirror files are not the source
//!
//! The reference keeps two copies of every migration: a TypeScript constant in
//! `src/cache/migrations/runner.ts`, and a `.sql` file "mirrored for grep-ability and
//! review". The constants are what runs. The files are documentation, and they do not
//! all say the same thing as the constants:
//!
//! | migration | mirror file | registry SQL | effect actually applied |
//! |---|---|---|---|
//! | 006 | comments only | `''` | guarded `ALTER TABLE url_cache ADD COLUMN http_status` |
//! | 007 | `DROP TABLE IF EXISTS lightpanda_routing;` | `''` | guarded `DROP` inside the post-step |
//! | 009 | **no file at all** | `''` | guarded `ALTER`s adding three completeness columns |
//! | 010 | `ALTER TABLE domain_routing ADD COLUMN solved_route TEXT;` | `''` | guarded `ALTER` inside the post-step |
//!
//! So a runner that scans the directory and executes what it finds is wrong twice
//! over: it would apply 010's unguarded `ALTER` *and* the post-step's guarded one, and
//! it would skip 009 entirely because there is no file to find. It would also work
//! perfectly on a fresh database, which is what makes it a trap rather than a bug —
//! the failure only appears on a directory that has already been migrated.
//!
//! `009` matters for this project: its columns are `content_completeness_*`, which the
//! `fetch` output reports through `content_completeness`.
//!
//! The registry below therefore mirrors `runner.ts`, migration for migration, and a
//! test asserts that the mirror files are not treated as executable.

use rusqlite::Connection;

/// One migration, as the reference's registry declares it.
pub struct Migration {
    /// Recorded in `schema_migrations`. Renaming one would orphan every directory in
    /// existence, so the reference's comment — "must never be renamed after release" —
    /// is a requirement here too.
    pub name: &'static str,
    /// Executed verbatim. Empty for the migrations whose whole effect is conditional.
    pub sql: &'static str,
    /// Skipped when the vector extension is unavailable, exactly as the reference does,
    /// so FTS5-only flows still work.
    pub requires_vec: bool,
    /// The conditional part, run in the same transaction as `sql`.
    pub post: Option<fn(&Connection) -> rusqlite::Result<()>>,
}

/// The base schema. Not a versioned migration in the reference either: it is issued on
/// every open, which is why every statement in it is `IF NOT EXISTS`.
pub const BASE_SCHEMA: &str = include_str!("../../ferret-core/migrations/000-base-schema.sql");

/// Every migration, in order.
pub fn migrations() -> &'static [Migration] {
    &[
        Migration {
            name: "001-sqlite-vec",
            sql: "",
            // The file's SQL is the reference's registry SQL, but it requires the `vec0`
            // virtual table module, which needs the loadable extension. The reference
            // skips this migration when the extension is missing; so does this build,
            // which never loads it.
            requires_vec: true,
            post: None,
        },
        Migration {
            name: "002-feed-items",
            sql: include_str!("../../ferret-core/migrations/002-feed-items.sql"),
            requires_vec: false,
            post: None,
        },
        Migration {
            name: "003-crawl-etags",
            sql: include_str!("../../ferret-core/migrations/003-crawl-etags.sql"),
            requires_vec: false,
            post: None,
        },
        Migration {
            name: "004-watch-jobs",
            sql: include_str!("../../ferret-core/migrations/004-watch-jobs.sql"),
            requires_vec: false,
            post: None,
        },
        Migration {
            name: "005-tls-routing",
            sql: include_str!("../../ferret-core/migrations/005-tls-routing.sql"),
            requires_vec: false,
            post: Some(|c| {
                add_columns(
                    c,
                    "domain_routing",
                    &[
                        ("prefer_tls_impersonation", "INTEGER DEFAULT 0"),
                        ("tls_success_count", "INTEGER DEFAULT 0"),
                    ],
                )
            }),
        },
        Migration {
            // Comments only in the mirror file; the effect is the guarded `ADD COLUMN`.
            name: "006-url-cache-http-status",
            sql: "",
            requires_vec: false,
            post: Some(|c| add_columns(c, "url_cache", &[("http_status", "INTEGER")])),
        },
        Migration {
            name: "007-drop-lp-routing",
            sql: "",
            requires_vec: false,
            post: Some(|c| {
                c.execute("DROP TABLE IF EXISTS lightpanda_routing", [])?;
                Ok(())
            }),
        },
        Migration {
            name: "008-antibot-clearance",
            sql: include_str!("../../ferret-core/migrations/008-antibot-clearance.sql"),
            requires_vec: false,
            post: Some(|c| {
                add_columns(
                    c,
                    "domain_routing",
                    &[
                        ("cf_clearance", "TEXT"),
                        ("clearance_ua", "TEXT"),
                        ("clearance_tier", "TEXT"),
                        ("clearance_expires_at", "TEXT"),
                        ("backoff_until", "TEXT"),
                        ("last_403_at", "TEXT"),
                    ],
                )
            }),
        },
        Migration {
            // No mirror file exists for this one; the reference declares it as an empty
            // SQL string plus a post-step, and so does this registry.
            name: "009-content-completeness",
            sql: "",
            requires_vec: false,
            post: Some(|c| {
                add_columns(
                    c,
                    "url_cache",
                    &[
                        ("content_completeness_level", "TEXT"),
                        ("content_completeness_reason", "TEXT"),
                        ("content_completeness_settled_by", "TEXT"),
                    ],
                )
            }),
        },
        Migration {
            // Mirror file carries an unguarded ALTER; the registry does not run it.
            name: "010-clearance-route",
            sql: "",
            requires_vec: false,
            post: Some(|c| add_columns(c, "domain_routing", &[("solved_route", "TEXT")])),
        },
    ]
}

/// Add each column that is not already there.
///
/// SQLite has no `ADD COLUMN IF NOT EXISTS`, and the reference guards on
/// `PRAGMA table_info` for the same reason: a database that was created by an older
/// build, or hand-patched, must not fail to open.
fn add_columns(c: &Connection, table: &str, columns: &[(&str, &str)]) -> rusqlite::Result<()> {
    let existing = columns_of(c, table)?;
    for (name, decl) in columns {
        if existing.iter().any(|c| c == name) {
            continue;
        }
        c.execute(&format!("ALTER TABLE {table} ADD COLUMN {name} {decl}"), [])?;
    }
    Ok(())
}

fn columns_of(c: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = c.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    rows.collect()
}

/// Apply the base schema and every pending migration.
///
/// Called on every open, because the base schema is `IF NOT EXISTS` throughout and a
/// directory from an older build may be missing a migration.
pub fn apply(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations ( name TEXT PRIMARY KEY, applied_at INTEGER NOT NULL )",
    )
    .map_err(|e| format!("could not create schema_migrations: {e}"))?;

    conn.execute_batch(BASE_SCHEMA)
        .map_err(|e| format!("base schema failed: {e}"))?;

    let applied =
        applied_names(conn).map_err(|e| format!("could not read schema_migrations: {e}"))?;
    let vec = crate::sqlite::vec_extension_available();

    for migration in migrations() {
        if applied.iter().any(|a| a == migration.name) {
            continue;
        }
        if migration.requires_vec && !vec {
            tracing::debug!(
                name = migration.name,
                "migration skipped: it needs the vector extension, which this build does not load"
            );
            continue;
        }
        run(conn, migration).map_err(|e| format!("migration {} failed: {e}", migration.name))?;
        tracing::debug!(name = migration.name, "migration applied");
    }
    Ok(())
}

fn run(conn: &Connection, migration: &Migration) -> rusqlite::Result<()> {
    conn.execute_batch("BEGIN")?;
    let outcome = (|| -> rusqlite::Result<()> {
        if !migration.sql.is_empty() {
            conn.execute_batch(migration.sql)?;
        }
        if let Some(post) = migration.post {
            post(conn)?;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        conn.execute(
            "INSERT INTO schema_migrations (name, applied_at) VALUES (?1, ?2)",
            rusqlite::params![migration.name, now],
        )?;
        Ok(())
    })();
    match outcome {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

fn applied_names(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT name FROM schema_migrations")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection {
        Connection::open_in_memory().unwrap()
    }

    #[test]
    fn every_registry_name_is_unique_and_ordered() {
        let names: Vec<&str> = migrations().iter().map(|m| m.name).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "a name is recorded twice");
        assert_eq!(names[0], "001-sqlite-vec");
        assert_eq!(names[names.len() - 1], "010-clearance-route");
    }

    #[test]
    fn a_vec_migration_is_skipped_without_the_extension() {
        let c = memory();
        apply(&c).unwrap();
        let applied = applied_names(&c).unwrap();
        assert!(
            !applied.iter().any(|n| n == "001-sqlite-vec"),
            "vector tables must not be created without vec0"
        );
        // ...but the migrations after it still ran, which is the point of skipping
        // rather than failing.
        assert!(applied.iter().any(|n| n == "009-content-completeness"));
    }

    /// The mirror files are documentation. If someone "simplifies" the runner into a
    /// directory scan, 010 applies its `ALTER` twice and 009 disappears — and both
    /// mistakes pass on a fresh database.
    #[test]
    fn the_mirror_files_are_not_the_source() {
        let file_010 = include_str!("../../ferret-core/migrations/010-clearance-route.sql");
        assert!(
            file_010.contains("ADD COLUMN solved_route"),
            "the mirror carries an unguarded ALTER"
        );
        let registry_010 = migrations()
            .iter()
            .find(|m| m.name == "010-clearance-route")
            .unwrap();
        assert_eq!(
            registry_010.sql, "",
            "the registry must not execute the mirror's unguarded ALTER"
        );
        assert!(
            registry_010.post.is_some(),
            "the guarded version runs instead"
        );

        // 009 has no mirror file at all, so a directory scan would lose it.
        let has_file_009 = std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../ferret-core/migrations/009-content-completeness.sql"
        ))
        .exists();
        assert!(
            !has_file_009,
            "if a 009 file appears, revisit this decision"
        );
        assert!(
            migrations()
                .iter()
                .any(|m| m.name == "009-content-completeness"),
            "009 exists only in the registry"
        );
    }

    #[test]
    fn applying_twice_is_harmless() {
        let c = memory();
        apply(&c).unwrap();
        let first = applied_names(&c).unwrap().len();
        apply(&c).unwrap();
        assert_eq!(applied_names(&c).unwrap().len(), first);
    }

    #[test]
    fn the_columns_the_fetch_output_reports_are_present() {
        let c = memory();
        apply(&c).unwrap();
        let columns = columns_of(&c, "url_cache").unwrap();
        for expected in [
            "http_status",
            "content_completeness_level",
            "content_completeness_reason",
            "content_completeness_settled_by",
        ] {
            assert!(
                columns.iter().any(|c| c == expected),
                "{expected} is missing; the wire contract reports it"
            );
        }
    }

    #[test]
    fn a_pre_existing_column_does_not_break_the_migration() {
        // The hand-patched-directory case the reference's PRAGMA guard exists for.
        let c = memory();
        c.execute_batch(BASE_SCHEMA).unwrap();
        c.execute_batch("ALTER TABLE url_cache ADD COLUMN http_status INTEGER")
            .unwrap();
        apply(&c).unwrap();
        assert!(
            columns_of(&c, "url_cache")
                .unwrap()
                .contains(&"http_status".to_string())
        );
    }
}
