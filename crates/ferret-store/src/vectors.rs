//! The local embedding table.
//!
//! `sqlite-vec` is a loadable native extension — a `.so`/`.dylib` per platform — so this build does
//! not have it (see [`crate::sqlite::vec_extension_available`]). What it has instead is a plain
//! table of `f32` blobs and a brute-force cosine scan in Rust. At the scale a personal cache reaches
//! — thousands of pages, not millions — the scan is microseconds per query and the arithmetic is
//! inspectable, which a missing extension is not.
//!
//! The table is created here rather than in `ferret-core/migrations/`, because that directory is
//! digest-checked against the reference and this table has no counterpart there. It is additive: a
//! directory written by the reference opens here and gains one empty table, and the reference's own
//! tables are untouched.
//!
//! **A vector is only valid for the model and width that produced it.** The primary key is the URL,
//! so a page has one current vector; switching models leaves the old rows, which the queries ignore
//! by filtering on `model`. Mixing widths in one comparison would make cosine meaningless, so a row
//! whose blob length disagrees with its recorded width is skipped and counted, never compared.

use ferret_core::vector::{from_bytes, to_bytes};
use rusqlite::{OptionalExtension, params};

use crate::{Store, StoreError};

/// A vector read back with the page it belongs to.
#[derive(Debug, Clone)]
pub struct StoredVector {
    pub url: String,
    pub title: String,
    pub content_hash: String,
    pub vector: Vec<f32>,
}

/// A cached page that has no current vector for the configured model.
#[derive(Debug, Clone)]
pub struct PageForEmbedding {
    pub url: String,
    pub title: String,
    pub markdown: String,
    pub content_hash: String,
}

impl PageForEmbedding {
    /// The text an embedding is computed over: the title, then the body, bounded.
    ///
    /// The bound is a transport limit, not a summary: an embedding service charges by the token and
    /// a 400 KB page would be refused or truncated by it anyway. The first few thousand characters
    /// are the part that says what the page is about.
    pub fn embed_text(&self) -> String {
        const MAX_BODY_CHARS: usize = 6_000;
        let mut text = String::with_capacity(self.title.len() + MAX_BODY_CHARS + 1);
        if !self.title.trim().is_empty() {
            text.push_str(self.title.trim());
            text.push('\n');
        }
        let body = self.markdown.trim();
        if body.len() <= MAX_BODY_CHARS {
            text.push_str(body);
        } else {
            let mut end = MAX_BODY_CHARS;
            while !body.is_char_boundary(end) {
                end -= 1;
            }
            text.push_str(&body[..end]);
        }
        text
    }
}

/// Create the table. Idempotent, and run on every open like the base schema.
pub(crate) fn ensure_schema(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS ferret_page_vectors (
             url TEXT PRIMARY KEY,
             model TEXT NOT NULL,
             dims INTEGER NOT NULL,
             content_hash TEXT NOT NULL,
             vector BLOB NOT NULL,
             updated_at TEXT NOT NULL DEFAULT (datetime('now'))
         );
         CREATE INDEX IF NOT EXISTS idx_ferret_page_vectors_model
             ON ferret_page_vectors(model);",
    )
}

impl Store {
    /// Write (or replace) the vector for one URL.
    pub fn put_vector(
        &self,
        url: &str,
        model: &str,
        dimensions: usize,
        content_hash: &str,
        vector: &[f32],
    ) -> Result<(), StoreError> {
        if vector.len() != dimensions {
            return Err(StoreError::Query(format!(
                "refusing a {}-component vector for a {}-dimension table",
                vector.len(),
                dimensions
            )));
        }
        self.conn().execute(
            "INSERT INTO ferret_page_vectors (url, model, dims, content_hash, vector, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, datetime('now'))
             ON CONFLICT(url) DO UPDATE SET
                 model = excluded.model,
                 dims = excluded.dims,
                 content_hash = excluded.content_hash,
                 vector = excluded.vector,
                 updated_at = excluded.updated_at",
            params![
                url,
                model,
                dimensions as i64,
                content_hash,
                to_bytes(vector)
            ],
        )?;
        Ok(())
    }

    /// How many usable vectors this model has.
    pub fn vector_count(&self, model: &str) -> Result<i64, StoreError> {
        let count: i64 = self.conn().query_row(
            "SELECT count(*) FROM ferret_page_vectors WHERE model = ?1",
            [model],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    /// Every usable vector for `model`, with the page's current title.
    ///
    /// A row whose blob does not hold exactly `dims` components is skipped: it cannot be compared
    /// with anything, and a cosine over a truncated vector is a number about nothing.
    pub fn vectors(&self, model: &str) -> Result<Vec<StoredVector>, StoreError> {
        self.vector_candidates(model, None, None)
    }

    /// Vectors for `model`, narrowed the way a cache filter narrows pages.
    ///
    /// The filter's **query** is deliberately not applied: the query is the text the vector leg
    /// compares against, so applying it as a full-text restriction would turn semantic retrieval
    /// back into keyword retrieval. `url_pattern` and `since` do apply — they say which pages the
    /// caller is willing to see, not what the pages must contain.
    pub fn vector_candidates(
        &self,
        model: &str,
        url_pattern: Option<&str>,
        since: Option<&str>,
    ) -> Result<Vec<StoredVector>, StoreError> {
        let conn = self.conn();
        let mut sql = String::from(
            "SELECT v.url, coalesce(c.title, ''), v.content_hash, v.dims, v.vector
             FROM ferret_page_vectors v
             LEFT JOIN url_cache c ON c.url = v.url
             WHERE v.model = ?1",
        );
        let mut values: Vec<String> = vec![model.to_string()];
        if let Some(pattern) = url_pattern {
            sql.push_str(" AND c.normalized_url GLOB ?2");
            values.push(pattern.to_string());
        }
        if let Some(since) = since {
            sql.push_str(if values.len() == 2 {
                " AND c.fetched_at > datetime(?3)"
            } else {
                " AND c.fetched_at > datetime(?2)"
            });
            values.push(since.to_string());
        }
        let mut statement = conn.prepare(&sql)?;
        let mut rows = statement.query(rusqlite::params_from_iter(values.iter()))?;
        let mut vectors = Vec::new();
        while let Some(row) = rows.next()? {
            let url: String = row.get(0)?;
            let title: String = row.get(1)?;
            let content_hash: String = row.get(2)?;
            let dims: i64 = row.get(3)?;
            let blob: Vec<u8> = row.get(4)?;
            let vector = from_bytes(&blob);
            if dims < 0 || vector.len() != dims as usize {
                tracing::warn!(
                    url,
                    recorded = dims,
                    actual = vector.len(),
                    "skipping a vector whose width disagrees with its row"
                );
                continue;
            }
            vectors.push(StoredVector {
                url,
                title,
                content_hash,
                vector,
            });
        }
        Ok(vectors)
    }

    /// The stored vector for one URL, when it matches `model` and its content hash is still current.
    ///
    /// A stale hash means the page changed after it was embedded; its vector describes text that is
    /// no longer there, so it is not returned as if it did.
    pub fn current_vector(
        &self,
        url: &str,
        model: &str,
        content_hash: &str,
    ) -> Result<Option<Vec<f32>>, StoreError> {
        let row = self
            .conn()
            .query_row(
                "SELECT v.vector, v.dims, v.content_hash FROM ferret_page_vectors v
                 WHERE v.url = ?1 AND v.model = ?2",
                params![url, model],
                |row| {
                    let blob: Vec<u8> = row.get(0)?;
                    let dims: i64 = row.get(1)?;
                    let hash: String = row.get(2)?;
                    Ok((blob, dims, hash))
                },
            )
            .optional()?;
        let Some((blob, dims, stored_hash)) = row else {
            return Ok(None);
        };
        if stored_hash != content_hash {
            return Ok(None);
        }
        let vector = from_bytes(&blob);
        if vector.len() != dims as usize {
            return Ok(None);
        }
        Ok(Some(vector))
    }

    /// Cached pages that need an embedding for `model`, newest first.
    ///
    /// `force` re-embeds every page with a body, whether or not it already has a current vector.
    /// Without it, a page whose `content_hash` changed is included: its vector is out of date.
    pub fn pages_for_embedding(
        &self,
        model: &str,
        limit: usize,
        force: bool,
    ) -> Result<Vec<PageForEmbedding>, StoreError> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT c.url, coalesce(c.title, ''), coalesce(c.markdown, ''),
                    coalesce(c.content_hash, '')
             FROM url_cache c
             LEFT JOIN ferret_page_vectors v ON v.url = c.url AND v.model = ?1
             WHERE c.markdown IS NOT NULL AND length(c.markdown) > 0
               AND (?2 = 1 OR v.url IS NULL
                    OR v.content_hash <> coalesce(c.content_hash, ''))
             ORDER BY c.fetched_at DESC
             LIMIT ?3",
        )?;
        let mut rows = statement.query(params![model, i64::from(force), limit as i64])?;
        let mut pages = Vec::new();
        while let Some(row) = rows.next()? {
            pages.push(PageForEmbedding {
                url: row.get(0)?,
                title: row.get(1)?,
                markdown: row.get(2)?,
                content_hash: row.get(3)?,
            });
        }
        Ok(pages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NewContent;

    /// Write a page and return the content hash the store computed for it.
    fn page(store: &Store, url: &str, body: &str) -> String {
        store
            .put_content(&NewContent {
                url: url.to_string(),
                title: Some(format!("title of {url}")),
                markdown: Some(body.to_string()),
                ..NewContent::default()
            })
            .expect("store");
        store
            .get_content(url)
            .expect("read")
            .expect("present")
            .content_hash
            .unwrap_or_default()
    }

    #[test]
    fn a_vector_round_trips_with_its_page() {
        let store = Store::in_memory().unwrap();
        let hash = page(&store, "https://a.example/", "body");
        store
            .put_vector("https://a.example/", "m", 3, &hash, &[0.25, -0.5, 1.0])
            .unwrap();

        assert_eq!(store.vector_count("m").unwrap(), 1);
        let vectors = store.vectors("m").unwrap();
        assert_eq!(vectors.len(), 1);
        assert_eq!(vectors[0].title, "title of https://a.example/");
        assert_eq!(vectors[0].vector, vec![0.25, -0.5, 1.0]);
    }

    #[test]
    fn a_width_mismatch_is_refused_on_write() {
        let store = Store::in_memory().unwrap();
        let error = store
            .put_vector("https://a.example/", "m", 3, "h", &[1.0, 2.0])
            .unwrap_err()
            .to_string();
        assert!(error.contains("2-component"), "{error}");
    }

    #[test]
    fn another_models_vectors_are_not_returned() {
        let store = Store::in_memory().unwrap();
        let hash = page(&store, "https://a.example/", "body");
        store
            .put_vector("https://a.example/", "small", 2, &hash, &[1.0, 0.0])
            .unwrap();
        assert_eq!(store.vector_count("large").unwrap(), 0);
        assert!(store.vectors("large").unwrap().is_empty());
        assert_eq!(store.vector_count("small").unwrap(), 1);
    }

    #[test]
    fn a_stale_content_hash_is_not_current() {
        let store = Store::in_memory().unwrap();
        let hash = page(&store, "https://a.example/", "body");
        store
            .put_vector("https://a.example/", "m", 2, "stale", &[1.0, 0.0])
            .unwrap();
        assert!(
            store
                .current_vector("https://a.example/", "m", &hash)
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .current_vector("https://a.example/", "m", "stale")
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn only_pages_with_a_body_are_candidates() {
        let store = Store::in_memory().unwrap();
        page(&store, "https://has.example/", "body");
        store
            .put_content(&NewContent {
                url: "https://empty.example/".to_string(),
                markdown: None,
                ..NewContent::default()
            })
            .unwrap();

        let pages = store.pages_for_embedding("m", 10, false).unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].url, "https://has.example/");
    }

    #[test]
    fn a_current_vector_is_skipped_unless_forced() {
        let store = Store::in_memory().unwrap();
        let hash = page(&store, "https://a.example/", "body");
        store
            .put_vector("https://a.example/", "m", 2, &hash, &[1.0, 0.0])
            .unwrap();
        assert!(
            store
                .pages_for_embedding("m", 10, false)
                .unwrap()
                .is_empty()
        );
        assert_eq!(store.pages_for_embedding("m", 10, true).unwrap().len(), 1);
    }

    #[test]
    fn a_changed_page_is_a_candidate_again() {
        let store = Store::in_memory().unwrap();
        let hash = page(&store, "https://a.example/", "body");
        store
            .put_vector("https://a.example/", "m", 2, &hash, &[1.0, 0.0])
            .unwrap();
        let changed = page(&store, "https://a.example/", "new body");
        let pages = store.pages_for_embedding("m", 10, false).unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].content_hash, changed);
    }

    #[test]
    fn the_embed_text_is_bounded_and_keeps_the_title() {
        let page = PageForEmbedding {
            url: "https://a.example/".to_string(),
            title: "A title".to_string(),
            markdown: "x".repeat(20_000),
            content_hash: "h".to_string(),
        };
        let text = page.embed_text();
        assert!(text.starts_with("A title\n"));
        assert_eq!(text.chars().count(), "A title\n".len() + 6_000);
    }

    /// A blob that disagrees with its recorded width is skipped, not compared.
    #[test]
    fn a_corrupt_row_is_skipped() {
        let store = Store::in_memory().unwrap();
        let hash = page(&store, "https://a.example/", "body");
        store
            .put_vector("https://a.example/", "m", 2, &hash, &[1.0, 0.0])
            .unwrap();
        store
            .conn()
            .execute(
                "UPDATE ferret_page_vectors SET dims = 5 WHERE url = 'https://a.example/'",
                [],
            )
            .unwrap();
        assert!(store.vectors("m").unwrap().is_empty());
        assert_eq!(
            store.vector_count("m").unwrap(),
            1,
            "the row is still there"
        );
    }
}
