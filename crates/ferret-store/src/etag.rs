//! The crawl validator table: `crawl_etags`.
//!
//! The schema is the reference's (`003-crawl-etags`), and the table survives a process boundary
//! so a re-crawl in a later run can revalidate instead of re-downloading. The reference's own
//! migration notes that its router does not expose conditional headers, so its table is
//! content-hash-aware only; this build does send them, which is a deliberate improvement recorded
//! in `docs/spec/sitemaps.md`.
//!
//! A URL is keyed exactly as enqueued. The crawl's canonical form is for identity and output, but
//! a validator is about one resource, and two spellings may legitimately 304 differently.

use rusqlite::{OptionalExtension, params};

use crate::{Store, StoreError};

/// One stored validator pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawlEtag {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

impl CrawlEtag {
    pub fn is_empty(&self) -> bool {
        self.etag.is_none() && self.last_modified.is_none()
    }
}

impl Store {
    /// Read the validators stored for a URL, if any.
    pub fn get_crawl_etag(&self, url: &str) -> Result<Option<CrawlEtag>, StoreError> {
        let row = self
            .conn()
            .query_row(
                "SELECT etag, last_modified FROM crawl_etags WHERE url = ?1 LIMIT 1",
                params![url],
                |r| {
                    Ok(CrawlEtag {
                        etag: r.get(0)?,
                        last_modified: r.get(1)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// Store (or replace) the validators a response carried.
    ///
    /// `fetched_at` is refreshed on every write, including a 304: the row records when the
    /// validator was last confirmed, which is what a future revalidation is standing on.
    pub fn put_crawl_etag(
        &self,
        url: &str,
        origin: &str,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<(), StoreError> {
        self.conn().execute(
            "INSERT OR REPLACE INTO crawl_etags (url, origin, etag, last_modified, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![url, origin, etag, last_modified, crate::timestamp::now()],
        )?;
        Ok(())
    }

    /// How many validators are stored, and how many carry an ETag specifically.
    pub fn crawl_etag_counts(&self) -> Result<(i64, i64), StoreError> {
        let total: i64 = self
            .conn()
            .query_row("SELECT count(*) FROM crawl_etags", [], |r| r.get(0))?;
        let with_etag: i64 = self.conn().query_row(
            "SELECT count(*) FROM crawl_etags WHERE etag IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        Ok((total, with_etag))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "ferret-etag-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("cache.db")).expect("open");
        (store, dir)
    }

    #[test]
    fn a_validator_round_trips_and_is_replaced() {
        let (store, dir) = store();
        assert_eq!(store.get_crawl_etag("https://e.com/a").unwrap(), None);

        store
            .put_crawl_etag(
                "https://e.com/a",
                "https://e.com",
                Some("\"v1\""),
                Some("Wed, 01 Jan 2026 00:00:00 GMT"),
            )
            .unwrap();
        let row = store.get_crawl_etag("https://e.com/a").unwrap().unwrap();
        assert_eq!(row.etag.as_deref(), Some("\"v1\""));
        assert_eq!(
            row.last_modified.as_deref(),
            Some("Wed, 01 Jan 2026 00:00:00 GMT")
        );

        store
            .put_crawl_etag("https://e.com/a", "https://e.com", Some("\"v2\""), None)
            .unwrap();
        let row = store.get_crawl_etag("https://e.com/a").unwrap().unwrap();
        assert_eq!(row.etag.as_deref(), Some("\"v2\""));
        assert_eq!(row.last_modified, None);
        assert_eq!(store.crawl_etag_counts().unwrap(), (1, 1));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_url_with_no_validator_is_reported_as_such() {
        let (store, dir) = store();
        store
            .put_crawl_etag("https://e.com/b", "https://e.com", None, Some("date"))
            .unwrap();
        let row = store.get_crawl_etag("https://e.com/b").unwrap().unwrap();
        assert!(row.etag.is_none());
        assert!(!row.is_empty());
        assert_eq!(store.crawl_etag_counts().unwrap(), (1, 0));
        let _ = std::fs::remove_dir_all(dir);
    }
}
