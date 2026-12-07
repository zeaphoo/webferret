//! The cache directory.
//!
//! One database, shared by both implementations, holding two kinds of thing the fast
//! path needs: page reads (`url_cache`) and answer sets (`search_cache`). Everything
//! else in the schema exists for tools this crate does not serve yet.
//!
//! # Why the schema is not defined here
//!
//! It is defined in `ferret-core/migrations/`, where a digest test compares the
//! directory against the reference checkout. That is the requirement
//! `core/cache-semantics` states — a directory written by either implementation is
//! readable by the other — and it only holds if there is exactly one copy of the
//! schema, in a place that cannot drift. See [`migrations`] for the registry that
//! decides what actually runs, and why the mirror files are not it.
//!
//! # Why there is no global
//!
//! The reference keeps a module-level database handle and closes it from a
//! process-exit hook, because its native vector extension has a destructor race. This
//! crate has no extension, so it has no race, so it has no hidden state: a [`Store`] is
//! opened by whoever needs it and dropped when they are done. An MCP session holds one
//! in its server struct, which is the same lifetime without the magic.

pub mod content;
pub mod diff;
pub mod etag;
pub mod filter;
pub mod migrations;
pub mod routing;
pub mod search;
pub mod sqlite;
pub mod timestamp;
pub mod url;
pub mod vectors;
pub mod watch;

use std::path::Path;

use rusqlite::Connection;

pub use content::{CachedContent, Completeness, NewContent};
pub use etag::CrawlEtag;
pub use filter::{CacheStats, ChangeVerdict, Filter, detect_change};
pub use routing::DomainRouting;
pub use search::{CachedAnswer, NewAnswer};
pub use url::normalize as normalize_url;
pub use vectors::{PageForEmbedding, StoredVector};
pub use watch::{JobStatus, NewJob, WatchJob};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("could not open the cache database at {path}: {message}")]
    Open { path: String, message: String },
    #[error("the cache database is at {path} and cannot be changed: {message}")]
    Schema { path: String, message: String },
    #[error("cache query failed: {0}")]
    Query(String),
    #[error("the cache directory could not be created at {path}: {message}")]
    DataDir { path: String, message: String },
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Query(e.to_string())
    }
}

/// How long a row is believed.
#[derive(Debug, Clone, Copy)]
pub struct Ttl {
    pub content_seconds: u64,
    pub search_seconds: u64,
}

impl Default for Ttl {
    fn default() -> Self {
        // The reference's defaults (`cacheTtlContent` 604800 s, `cacheTtlSearch`
        // 86400 s). A week for a page, a day for an answer set: a page changes when its
        // author changes it, a set of search results changes when the web notices.
        Self {
            content_seconds: 604_800,
            search_seconds: 86_400,
        }
    }
}

/// An open cache database.
///
/// The connection sits behind a mutex so the store is `Send + Sync`. That is not
/// defensive: an MCP server holds one for the life of the session and `rmcp` requires
/// `Sync`, while `rusqlite::Connection` is neither `Sync` nor usable from two threads at
/// once. A mutex states the real constraint — SQLite serialises writers anyway — instead
/// of hiding it behind a new connection per call, which would multiply the WAL and lose
/// the in-memory test shape.
pub struct Store {
    conn: std::sync::Mutex<Connection>,
    path: String,
    ttl: Ttl,
}

impl Store {
    /// The connection, locked for the length of one statement.
    ///
    /// A poisoned lock means another thread panicked while holding it. Recovering is
    /// right here: the database is not left in a half-written state by a panic in Rust
    /// code, because every write is inside a transaction.
    pub(crate) fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").field("path", &self.path).finish()
    }
}

impl Store {
    /// Open (or create) the cache database at `path`, applying any pending migrations.
    ///
    /// The parent directory is created if it is missing, because a caller asking for
    /// `~/.ferret/cache.db` on a fresh machine means "make it", not "fail".
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::open_with(path, Ttl::default())
    }

    pub fn open_with(path: &Path, ttl: Ttl) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| StoreError::DataDir {
                path: parent.display().to_string(),
                message: e.to_string(),
            })?;
        }
        let conn = Connection::open(path).map_err(|e| StoreError::Open {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
        let mut store = Self {
            conn: std::sync::Mutex::new(conn),
            path: path.display().to_string(),
            ttl,
        };
        store.configure()?;
        store.apply_migrations()?;
        store.ensure_local_schema()?;
        Ok(store)
    }

    /// An in-memory database with the same schema, for tests.
    pub fn in_memory() -> Result<Self, StoreError> {
        Self::in_memory_with(Ttl::default())
    }

    pub fn in_memory_with(ttl: Ttl) -> Result<Self, StoreError> {
        let mut store = Self {
            conn: std::sync::Mutex::new(Connection::open_in_memory()?),
            path: ":memory:".to_string(),
            ttl,
        };
        store.configure()?;
        store.apply_migrations()?;
        store.ensure_local_schema()?;
        Ok(store)
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn ttl(&self) -> Ttl {
        self.ttl
    }

    /// Apply the pragmas the reference applies, and lock the file down.
    ///
    /// `foreign_keys` is on even though this change's two tables declare no foreign
    /// keys: the migrations create tables that do, and turning it on conditionally
    /// would make the two implementations disagree about the same file.
    ///
    /// `busy_timeout` is not in the reference's list of pragmas, because the reference does not
    /// need to write it: better-sqlite3 opens every database with a **5000 ms** timeout by
    /// default. rusqlite's default is 0 — so a read that arrived while another connection held
    /// the write lock failed instantly here and waited five seconds there. The visible symptom
    /// was a cache that silently stopped hitting under concurrency: `get_search` returns an
    /// error, the search logs a warning and dispatches, and the caller pays for a search that a
    /// stored answer would have served. Found by a cache test that failed one run in seven.
    fn configure(&mut self) -> Result<(), StoreError> {
        self.conn()
            .execute_batch(
                "PRAGMA journal_mode = WAL;\
                 PRAGMA synchronous = NORMAL;\
                 PRAGMA foreign_keys = ON;\
                 PRAGMA busy_timeout = 5000;",
            )
            .map_err(|e| StoreError::Open {
                path: self.path.clone(),
                message: e.to_string(),
            })?;
        if self.path != ":memory:" {
            sqlite::restrict_mode(&self.path);
            sqlite::restrict_mode(&format!("{}-wal", self.path));
            sqlite::restrict_mode(&format!("{}-shm", self.path));
        }
        Ok(())
    }

    /// The base schema, then every migration that has not been applied yet.
    fn apply_migrations(&mut self) -> Result<(), StoreError> {
        let conn = self.conn();
        migrations::apply(&conn).map_err(|e| StoreError::Schema {
            path: self.path.clone(),
            message: e,
        })
    }

    /// Tables this build adds that the reference has no counterpart for.
    ///
    /// Kept out of the migration registry so `migrations_are_verbatim` still compares exactly the
    /// reference's set. Every statement is `IF NOT EXISTS`: an existing directory gains the table
    /// on first open and nothing else changes.
    fn ensure_local_schema(&mut self) -> Result<(), StoreError> {
        let conn = self.conn();
        vectors::ensure_schema(&conn).map_err(|e| StoreError::Schema {
            path: self.path.clone(),
            message: e.to_string(),
        })
    }

    /// Row counts and age of the cache, for `ferret cache stats`.
    pub fn stats(&self) -> Result<Stats, StoreError> {
        let conn = self.conn();
        let pages: i64 = conn.query_row("SELECT count(*) FROM url_cache", [], |r| r.get(0))?;
        let answers: i64 = conn.query_row("SELECT count(*) FROM search_cache", [], |r| r.get(0))?;
        let newest: Option<String> =
            conn.query_row("SELECT max(fetched_at) FROM url_cache", [], |r| r.get(0))?;
        let oldest: Option<String> =
            conn.query_row("SELECT min(fetched_at) FROM url_cache", [], |r| r.get(0))?;
        let migrations: i64 =
            conn.query_row("SELECT count(*) FROM schema_migrations", [], |r| r.get(0))?;
        Ok(Stats {
            pages,
            answers,
            migrations,
            newest_capture: newest,
            oldest_capture: oldest,
            bytes: std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0),
            vec_extension: sqlite::vec_extension_available(),
        })
    }
}

/// What `ferret cache stats` reports.
#[derive(Debug, Clone)]
pub struct Stats {
    pub pages: i64,
    pub answers: i64,
    pub migrations: i64,
    pub newest_capture: Option<String>,
    pub oldest_capture: Option<String>,
    pub bytes: u64,
    /// False in every build so far: `sqlite-vec` is a loadable extension and this
    /// crate does not load it. Reported rather than hidden, because a vector search
    /// that silently returns nothing is worse than one that says why.
    pub vec_extension: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_directory_is_migrated() {
        let store = Store::in_memory().unwrap();
        let stats = store.stats().unwrap();
        assert_eq!(stats.pages, 0);
        assert_eq!(stats.answers, 0);
        // Every migration except the vector one, plus the base schema in its own row.
        assert!(stats.migrations >= 8, "{} applied", stats.migrations);
    }

    #[test]
    fn reopening_applies_nothing() {
        let dir = tempdir();
        let path = dir.join("cache.db");
        let first = Store::open(&path).unwrap();
        let applied = first.stats().unwrap().migrations;
        let rows: i64 = first
            .conn()
            .query_row("SELECT count(*) FROM schema_migrations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, applied);
        drop(first);

        let second = Store::open(&path).unwrap();
        assert_eq!(second.stats().unwrap().migrations, applied);
        let rows: i64 = second
            .conn()
            .query_row("SELECT count(*) FROM schema_migrations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, applied, "no migration ran twice");
    }

    #[test]
    fn the_database_file_is_owner_only() {
        let dir = tempdir();
        let path = dir.join("cache.db");
        let _store = Store::open(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(
                mode, 0o600,
                "the cache holds clearance tokens in later changes"
            );
        }
    }

    #[test]
    fn the_fts_table_exists_so_page_search_can_rank() {
        let store = Store::in_memory().unwrap();
        store
            .conn()
            .execute_batch("INSERT INTO url_cache (url, normalized_url, title, markdown, fetched_at) VALUES ('https://e.com/a', 'https://e.com/a', 'Tokio runtime', 'an async runtime', '2026-01-01 00:00:00')")
            .unwrap();
        let n: i64 = store
            .conn()
            .query_row(
                "SELECT count(*) FROM url_cache_fts WHERE url_cache_fts MATCH 'tokio'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "the insert trigger keeps the FTS index in step");
    }

    /// A lock held elsewhere must be waited for, not failed on.
    ///
    /// The reference gets this from better-sqlite3's 5000 ms default; rusqlite's is 0, so the
    /// pragma has to be written out. Without it a concurrent reader gets `SQLITE_BUSY`
    /// immediately and the search path treats that as "no cached answer".
    #[test]
    fn the_busy_timeout_is_the_reference_s() {
        let store = Store::in_memory().unwrap();
        let timeout: i64 = store
            .conn()
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .unwrap();
        assert_eq!(timeout, 5000);
    }

    fn tempdir() -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "ferret-store-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }
}
