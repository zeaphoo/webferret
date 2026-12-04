//! Page reads: the `url_cache` table.
//!
//! One row per page. The row is what makes a second fetch free and, later, what makes
//! `diff` and `watch` possible.

use rusqlite::{OptionalExtension, params};

use crate::timestamp;
use crate::url::normalize;
use crate::{Store, StoreError};

/// A row, read back.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedContent {
    pub id: i64,
    pub url: String,
    pub normalized_url: String,
    pub title: Option<String>,
    pub markdown: Option<String>,
    pub raw_html: Option<String>,
    pub metadata: Option<String>,
    pub links: Option<String>,
    pub images: Option<String>,
    pub fetch_method: Option<String>,
    pub extractor_used: Option<String>,
    pub content_hash: Option<String>,
    pub http_status: Option<u16>,
    /// `YYYY-MM-DD HH:MM:SS`, UTC.
    pub fetched_at: String,
    pub expires_at: Option<String>,
    pub completeness: Completeness,
}

/// How complete the captured body was judged to be.
///
/// Migration `009` adds these columns; the reference reports them on the wire as
/// `content_completeness`. A `shell` capture is one where the page's own frame was
/// stored but its content had not arrived — treating that as a hit is how a reader ends
/// up with a beautifully formatted page of nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Completeness {
    pub level: Option<String>,
    pub reason: Option<String>,
    pub settled_by: Option<String>,
}

impl Completeness {
    pub fn is_shell(&self) -> bool {
        self.level.as_deref() == Some("shell")
    }
}

/// A row to write.
#[derive(Debug, Clone, Default)]
pub struct NewContent {
    pub url: String,
    pub title: Option<String>,
    pub markdown: Option<String>,
    pub raw_html: Option<String>,
    /// Already-serialized JSON, so the store does not need to know the shape.
    pub metadata: Option<String>,
    pub links: Option<String>,
    pub images: Option<String>,
    pub fetch_method: Option<String>,
    pub extractor_used: Option<String>,
    pub http_status: Option<u16>,
    pub completeness: Completeness,
}

impl Store {
    /// Write a successful read.
    ///
    /// The content hash is computed here rather than by the caller: it is the one field
    /// that must agree between two implementations for `diff` to work, and a hash of
    /// "whatever the caller passed" would not.
    ///
    /// Replaces an existing row for the same page, which is what makes `--force-refresh`
    /// a refresh rather than a second row.
    pub fn put_content(&self, entry: &NewContent) -> Result<(), StoreError> {
        let normalized = normalize(&entry.url);
        let hash = sha256_hex(entry.markdown.as_deref().unwrap_or(""));
        let now = timestamp::now();
        let expires = timestamp::now_plus(self.ttl().content_seconds);

        self.conn().execute(
            "INSERT OR REPLACE INTO url_cache ( url, normalized_url, title, markdown, raw_html, metadata, links, images, fetch_method, extractor_used, content_hash, fetched_at, expires_at, http_status, content_completeness_level, content_completeness_reason, content_completeness_settled_by ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            params![
                entry.url,
                normalized,
                entry.title,
                entry.markdown,
                entry.raw_html,
                entry.metadata,
                entry.links,
                entry.images,
                entry.fetch_method,
                entry.extractor_used,
                hash,
                now,
                expires,
                entry.http_status,
                entry.completeness.level,
                entry.completeness.reason,
                entry.completeness.settled_by,
            ],
        )?;
        Ok(())
    }

    /// Read a page by any spelling of its URL.
    pub fn get_content(&self, url: &str) -> Result<Option<CachedContent>, StoreError> {
        let normalized = normalize(url);
        let row = self
            .conn()
            .query_row(
                "SELECT id, url, normalized_url, title, markdown, raw_html, metadata, links, images, fetch_method, extractor_used, content_hash, http_status, fetched_at, expires_at, content_completeness_level, content_completeness_reason, content_completeness_settled_by FROM url_cache WHERE normalized_url = ?1 LIMIT 1",
                params![normalized],
                map_row,
            )
            .optional()?;
        Ok(row)
    }

    /// Whether a row may be served: it exists, and its expiry has not passed.
    ///
    /// A shell capture is *usable* here and judged stale by the fetch path, because
    /// whether a re-fetch is possible depends on the mode the caller asked for.
    pub fn usable_content(&self, url: &str) -> Result<Option<CachedContent>, StoreError> {
        let Some(row) = self.get_content(url)? else {
            return Ok(None);
        };
        match row.expires_at.as_deref() {
            Some(at) if timestamp::is_expired(at) => Ok(None),
            _ => Ok(Some(row)),
        }
    }

    /// Full-text search over cached pages, best first.
    ///
    /// Uses the FTS5 table the base schema maintains with triggers, so `ferret cache
    /// query` searches page text rather than URLs.
    pub fn query_content(
        &self,
        text: &str,
        limit: usize,
    ) -> Result<Vec<CachedContent>, StoreError> {
        let match_expression = fts_expression(text);
        if match_expression.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT c.id, c.url, c.normalized_url, c.title, c.markdown, c.raw_html, c.metadata, c.links, c.images, c.fetch_method, c.extractor_used, c.content_hash, c.http_status, c.fetched_at, c.expires_at, c.content_completeness_level, c.content_completeness_reason, c.content_completeness_settled_by FROM url_cache c JOIN url_cache_fts f ON c.id = f.rowid WHERE url_cache_fts MATCH ?1 ORDER BY rank LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![match_expression, limit as i64], map_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Rows, newest first, for `ferret cache ls`.
    pub fn list_content(&self, limit: usize) -> Result<Vec<CachedContent>, StoreError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, url, normalized_url, title, markdown, raw_html, metadata, links, images, fetch_method, extractor_used, content_hash, http_status, fetched_at, expires_at, content_completeness_level, content_completeness_reason, content_completeness_settled_by FROM url_cache ORDER BY fetched_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], map_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn delete_content(&self, url: &str) -> Result<usize, StoreError> {
        let normalized = normalize(url);
        Ok(self.conn().execute(
            "DELETE FROM url_cache WHERE normalized_url = ?1",
            params![normalized],
        )?)
    }

    /// Delete every page whose expiry has passed. Returns how many went.
    pub fn purge_expired_content(&self) -> Result<usize, StoreError> {
        let now = timestamp::now();
        Ok(self.conn().execute(
            "DELETE FROM url_cache WHERE expires_at IS NOT NULL AND expires_at < ?1",
            params![now],
        )?)
    }

    pub fn delete_all_content(&self) -> Result<usize, StoreError> {
        Ok(self.conn().execute("DELETE FROM url_cache", [])?)
    }
}

fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CachedContent> {
    Ok(CachedContent {
        id: row.get(0)?,
        url: row.get(1)?,
        normalized_url: row.get(2)?,
        title: row.get(3)?,
        markdown: row.get(4)?,
        raw_html: row.get(5)?,
        metadata: row.get(6)?,
        links: row.get(7)?,
        images: row.get(8)?,
        fetch_method: row.get(9)?,
        extractor_used: row.get(10)?,
        content_hash: row.get(11)?,
        http_status: row.get::<_, Option<i64>>(12)?.map(|v| v as u16),
        fetched_at: row.get(13)?,
        expires_at: row.get(14)?,
        completeness: Completeness {
            level: row.get(15)?,
            reason: row.get(16)?,
            settled_by: row.get(17)?,
        },
    })
}

/// Turn user text into an FTS5 expression that cannot be a syntax error.
///
/// A bare `MATCH` treats `-`, `*`, `"`, `(` and `:` as operators, so `rust -async`
/// or an unbalanced quote throws instead of searching. Every term is quoted and
/// OR-ed: a caller typing words wants pages mentioning them, not a query language.
fn fts_expression(text: &str) -> String {
    let terms: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{}\"", t.replace('"', "")))
        .collect();
    terms.join(" OR ")
}

pub fn sha256_hex(text: &str) -> String {
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    hasher.update(text.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Store, Ttl};

    fn store() -> Store {
        Store::in_memory().unwrap()
    }

    fn entry(url: &str, markdown: &str) -> NewContent {
        NewContent {
            url: url.to_string(),
            title: Some("A page".to_string()),
            markdown: Some(markdown.to_string()),
            fetch_method: Some("http".to_string()),
            http_status: Some(200),
            ..Default::default()
        }
    }

    #[test]
    fn cache_round_trip_preserves_every_field() {
        let s = store();
        let mut wrote = entry("https://example.com/a", "# heading");
        wrote.raw_html = Some("<h1>heading</h1>".to_string());
        wrote.metadata = Some(r#"{"lang":"en"}"#.to_string());
        wrote.links = Some(r#"["https://example.com/b"]"#.to_string());
        wrote.images = Some("[]".to_string());
        wrote.extractor_used = Some("readability".to_string());
        wrote.completeness = Completeness {
            level: Some("full".to_string()),
            reason: Some("stability poll settled".to_string()),
            settled_by: Some("dom".to_string()),
        };
        s.put_content(&wrote).unwrap();

        let read = s.get_content("https://example.com/a").unwrap().unwrap();
        assert_eq!(read.url, "https://example.com/a");
        assert_eq!(read.title.as_deref(), Some("A page"));
        assert_eq!(read.markdown.as_deref(), Some("# heading"));
        assert_eq!(read.raw_html.as_deref(), Some("<h1>heading</h1>"));
        assert_eq!(read.metadata.as_deref(), Some(r#"{"lang":"en"}"#));
        assert_eq!(read.fetch_method.as_deref(), Some("http"));
        assert_eq!(read.extractor_used.as_deref(), Some("readability"));
        assert_eq!(read.http_status, Some(200));
        assert_eq!(read.completeness.level.as_deref(), Some("full"));
        assert_eq!(read.completeness.settled_by.as_deref(), Some("dom"));
        assert_eq!(read.content_hash, Some(sha256_hex("# heading")));
        assert!(read.expires_at.is_some());
    }

    #[test]
    fn a_read_by_either_spelling_hits_one_row() {
        let s = store();
        s.put_content(&entry("https://www.example.com/a/?utm_source=x", "body"))
            .unwrap();
        assert!(s.get_content("https://example.com/a").unwrap().is_some());
        assert_eq!(s.stats().unwrap().pages, 1);
    }

    #[test]
    fn a_refresh_replaces_rather_than_duplicates() {
        let s = store();
        s.put_content(&entry("https://example.com/a", "first"))
            .unwrap();
        s.put_content(&entry("https://example.com/a", "second"))
            .unwrap();
        assert_eq!(s.stats().unwrap().pages, 1);
        assert_eq!(
            s.get_content("https://example.com/a")
                .unwrap()
                .unwrap()
                .markdown
                .as_deref(),
            Some("second")
        );
    }

    #[test]
    fn a_row_past_its_expiry_is_not_usable() {
        let s = Store::in_memory_with(Ttl {
            content_seconds: 0,
            search_seconds: 0,
        })
        .unwrap();
        s.put_content(&entry("https://example.com/a", "body"))
            .unwrap();
        assert!(s.get_content("https://example.com/a").unwrap().is_some());
        // The expiry was "now", so it is not in the future.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert!(
            s.usable_content("https://example.com/a").unwrap().is_none(),
            "an expired row must be a miss, not a hit"
        );
    }

    #[test]
    fn a_fresh_row_is_usable() {
        let s = store();
        s.put_content(&entry("https://example.com/a", "body"))
            .unwrap();
        assert!(s.usable_content("https://example.com/a").unwrap().is_some());
    }

    #[test]
    fn a_shell_capture_is_marked_as_one() {
        let s = store();
        let mut e = entry("https://example.com/spa", "loading…");
        e.completeness = Completeness {
            level: Some("shell".to_string()),
            ..Default::default()
        };
        s.put_content(&e).unwrap();
        let read = s.get_content("https://example.com/spa").unwrap().unwrap();
        assert!(read.completeness.is_shell());
    }

    #[test]
    fn query_finds_pages_by_their_text() {
        let s = store();
        s.put_content(&entry(
            "https://example.com/a",
            "logical replication in postgres",
        ))
        .unwrap();
        s.put_content(&entry("https://example.com/b", "garden furniture"))
            .unwrap();
        let hits = s.query_content("replication", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].url, "https://example.com/a");
    }

    #[test]
    fn a_query_full_of_fts_syntax_is_still_a_query() {
        let s = store();
        s.put_content(&entry("https://example.com/a", "async runtime"))
            .unwrap();
        for text in ["rust -async", "\"unbalanced", "a: b", "*", "AND OR"] {
            let _ = s
                .query_content(text, 10)
                .expect("must not be a syntax error");
        }
        assert_eq!(s.query_content("async", 10).unwrap().len(), 1);
    }

    #[test]
    fn listing_is_newest_first() {
        let s = store();
        s.put_content(&entry("https://example.com/one", "a"))
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        s.put_content(&entry("https://example.com/two", "b"))
            .unwrap();
        let rows = s.list_content(10).unwrap();
        assert_eq!(rows.len(), 2);
        // Ties are possible within one second; both must be present and ordered by time
        // when they differ.
        assert!(rows[0].fetched_at >= rows[1].fetched_at);
    }

    #[test]
    fn deleting_and_purging_report_what_they_removed() {
        let s = store();
        s.put_content(&entry("https://example.com/a", "a")).unwrap();
        s.put_content(&entry("https://example.com/b", "b")).unwrap();
        assert_eq!(s.delete_content("https://example.com/a").unwrap(), 1);
        assert_eq!(s.stats().unwrap().pages, 1);
        assert_eq!(s.delete_all_content().unwrap(), 1);
        assert_eq!(s.stats().unwrap().pages, 0);
    }

    #[test]
    fn the_hash_is_of_the_markdown_and_is_stable() {
        assert_eq!(sha256_hex(""), sha256_hex(""));
        assert_ne!(sha256_hex("a"), sha256_hex("b"));
        assert_eq!(sha256_hex("a").len(), 64);
    }
}
