//! The parts of the database that are about the file rather than the data.

/// The database holds session-bearing anti-bot clearance tokens in later changes
/// (`cf_clearance` in `domain_routing`), so the file is owner-only rather than the
/// default `0644`. Same reasoning, same mode, as the reference.
const FILE_MODE: u32 = 0o600;

/// Restrict a database file, or a `-wal`/`-shm` sidecar, to owner-only.
///
/// A missing sidecar is not an error: WAL checkpoints them away, and they are created
/// lazily on the first write.
pub fn restrict_mode(path: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match std::fs::metadata(path) {
            Ok(meta) => {
                let mut perms = meta.permissions();
                perms.set_mode(FILE_MODE);
                if let Err(e) = std::fs::set_permissions(path, perms) {
                    tracing::warn!(path, error = %e, "could not restrict the cache file's permissions");
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!(path, error = %e, "could not read the cache file's permissions")
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// Whether the `sqlite-vec` loadable extension is in use.
///
/// False, and expected to stay false in this build. `sqlite-vec` is a loadable native
/// extension rather than part of bundled SQLite, so loading it means shipping or
/// downloading a `.so`/`.dylib` per platform. The reference soft-fails it too. Reported
/// rather than hidden: a vector search that silently returns nothing is worse than one
/// that says why it cannot run.
pub fn vec_extension_available() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole schema depends on FTS5, and a host SQLite might not have it. Verified
    /// here rather than discovered at migration time.
    #[test]
    fn fts5_is_compiled_in() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE VIRTUAL TABLE probe USING fts5(body);")
            .expect("bundled SQLite must provide fts5");
        conn.execute(
            "INSERT INTO probe VALUES ('a logical replication guide')",
            [],
        )
        .unwrap();
        let hits: i64 = conn
            .query_row(
                "SELECT count(*) FROM probe WHERE probe MATCH 'replication'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hits, 1);
    }

    #[test]
    fn the_vector_extension_is_reported_as_absent() {
        assert!(!vec_extension_available());
    }
}
