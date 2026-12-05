//! The filter `cache` puts in front of the page store: a full-text query, a URL GLOB and a
//! `since` bound, alone or together, for searching, for clearing, and for asking what changed.
//!
//! Transcribed from `cache/store.ts`. Two details there are load-bearing and are kept:
//! the pattern matches the **normalised** URL (so `www.` is already gone and a pattern written
//! with it matches nothing — a capture found this), and FTS terms are implicitly AND-ed,
//! unlike `find-similar`, which OR-s them on purpose.

use rusqlite::{OptionalExtension, params};

use crate::content::{CachedContent, map_row};
use crate::timestamp;
use crate::{Store, StoreError};

/// What a caller narrowed by. Every field is optional and they intersect.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub query: Option<String>,
    /// A GLOB pattern over `normalized_url`.
    pub url_pattern: Option<String>,
    /// A lower bound on `fetched_at`, as text the database can compare.
    pub since: Option<String>,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        self.query.is_none() && self.url_pattern.is_none() && self.since.is_none()
    }
}

const COLUMNS: &str = "c.id, c.url, c.normalized_url, c.title, c.markdown, c.raw_html, c.metadata, c.links, c.images, c.fetch_method, c.extractor_used, c.content_hash, c.http_status, c.fetched_at, c.expires_at, c.content_completeness_level, c.content_completeness_reason, c.content_completeness_settled_by";

/// The two columns change detection needs, read in one query.
pub type StoredHashAndStatus = (Option<String>, Option<u16>);

/// What `cache stats` reports: the size of the store in rows, bytes and time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CacheStats {
    pub total_urls: i64,
    pub total_size_mb: f64,
    /// `YYYY-MM-DD HH:MM:SS`, or empty when the store is empty — the reference reports `''`
    /// rather than null here, and a caller reading `oldest` does not want to special-case it.
    pub oldest: String,
    pub newest: String,
}

impl Store {
    /// Rows matching every part of the filter, best first when there is a query.
    ///
    /// Without a query the order is newest-first: a caller who filtered by URL pattern asked
    /// for "what do I have", not "what ranks".
    pub fn search_filtered(
        &self,
        filter: &Filter,
        limit: usize,
    ) -> Result<Vec<CachedContent>, StoreError> {
        let mut conditions = Vec::new();
        let mut values: Vec<String> = Vec::new();
        let mut from = "url_cache c".to_string();

        if let Some(query) = filter.query.as_deref().filter(|q| !q.trim().is_empty()) {
            let sanitized = sanitize_fts_query(query);
            if sanitized.is_empty() {
                return Ok(Vec::new());
            }
            from = "url_cache c JOIN url_cache_fts f ON c.id = f.rowid".to_string();
            conditions.push("url_cache_fts MATCH ?".to_string());
            values.push(sanitized);
        }
        if let Some(pattern) = filter.url_pattern.as_deref() {
            conditions.push("c.normalized_url GLOB ?".to_string());
            values.push(pattern.to_string());
        }
        if let Some(since) = filter.since.as_deref() {
            conditions.push("c.fetched_at > datetime(?)".to_string());
            values.push(since.to_string());
        }

        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };
        let order = if filter.query.is_some() {
            "ORDER BY rank"
        } else {
            "ORDER BY c.fetched_at DESC"
        };
        let sql = format!("SELECT {COLUMNS} FROM {from} {where_clause} {order} LIMIT ?",);
        values.push(limit.max(1).to_string());

        let conn = self.conn();
        let mut stmt = conn.prepare(&sql)?;
        let params: Vec<&dyn rusqlite::ToSql> =
            values.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
        let rows = stmt.query_map(params.as_slice(), map_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Delete everything the filter matches and report how many rows went.
    ///
    /// The caller is responsible for refusing an empty filter: "delete everything" is a
    /// different request with its own name.
    pub fn clear_filtered(&self, filter: &Filter) -> Result<usize, StoreError> {
        let mut conditions = Vec::new();
        let mut values: Vec<String> = Vec::new();
        if let Some(query) = filter.query.as_deref().filter(|q| !q.trim().is_empty()) {
            let sanitized = sanitize_fts_query(query);
            conditions.push(
                "id IN (SELECT c.id FROM url_cache c JOIN url_cache_fts f ON c.id = f.rowid WHERE url_cache_fts MATCH ?)"
                    .to_string(),
            );
            values.push(sanitized);
        }
        if let Some(pattern) = filter.url_pattern.as_deref() {
            conditions.push("normalized_url GLOB ?".to_string());
            values.push(pattern.to_string());
        }
        if let Some(since) = filter.since.as_deref() {
            conditions.push("fetched_at > datetime(?)".to_string());
            values.push(since.to_string());
        }
        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };
        let sql = format!("DELETE FROM url_cache {where_clause}");
        let conn = self.conn();
        let params: Vec<&dyn rusqlite::ToSql> =
            values.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
        Ok(conn.execute(&sql, params.as_slice())?)
    }

    /// Rows, characters and time span. `total_size_mb` counts the markdown and the stored
    /// HTML in characters (the reference's `LENGTH`), not the database file on disk.
    pub fn cache_stats(&self) -> Result<CacheStats, StoreError> {
        let conn = self.conn();
        let (total_urls, total_chars, oldest, newest) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(LENGTH(markdown) + LENGTH(COALESCE(raw_html, ''))), 0), MIN(fetched_at), MAX(fetched_at) FROM url_cache",
            [],
            |row| {
                let chars: i64 = row.get(1)?;
                let oldest: Option<String> = row.get(2)?;
                let newest: Option<String> = row.get(3)?;
                Ok((row.get::<_, i64>(0)?, chars, oldest, newest))
            },
        )?;
        // Rounded to six decimals, which is what the reference's `Math.round(x * 1e6) / 1e6`
        // produces and what the captures show (`10.623989`).
        let megabytes = ((total_chars as f64 / (1024.0 * 1024.0)) * 1e6).round() / 1e6;
        Ok(CacheStats {
            total_urls,
            total_size_mb: megabytes,
            oldest: oldest.unwrap_or_default(),
            newest: newest.unwrap_or_default(),
        })
    }

    /// The previous body hash and status for a URL, in one read.
    pub fn hash_and_status(&self, url: &str) -> Result<Option<StoredHashAndStatus>, StoreError> {
        let normalized = crate::url::normalize(url);
        let conn = self.conn();
        conn.query_row(
            "SELECT content_hash, http_status FROM url_cache WHERE normalized_url = ?1 LIMIT 1",
            params![normalized],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<i64>>(1)?.map(|v| v as u16),
                ))
            },
        )
        .optional()
        .map_err(StoreError::from)
    }
}

/// What the reference's change detector concluded.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeVerdict {
    pub changed: bool,
    pub previous_hash: Option<String>,
    pub diff_summary: Option<String>,
    /// Set when the upstream status flipped, so a caller can tell a 200→404 from an edit.
    pub previous_http_status: Option<u16>,
}

/// Compare a fresh read against values read beforehand.
///
/// The values are passed in because a re-fetch *writes*: this port's fetch path stores what it
/// read, so a comparison against the store afterwards would compare the page with itself and
/// always answer "unchanged". The reference does not hit this because its router never writes —
/// the same reason its `detectChange` can read the row after the fetch.
pub fn compare_change(
    previous_hash: Option<&str>,
    previous_status: Option<u16>,
    previous_markdown: Option<&str>,
    new_markdown: &str,
    new_http_status: Option<u16>,
) -> ChangeVerdict {
    let unchanged = ChangeVerdict {
        changed: false,
        previous_hash: None,
        diff_summary: None,
        previous_http_status: None,
    };
    let Some(previous_hash) = previous_hash else {
        return unchanged;
    };

    let new_hash = crate::content::sha256_hex(new_markdown);
    let status_changed = matches!((previous_status, new_http_status), (Some(a), Some(b)) if a != b);
    if new_hash == previous_hash && !status_changed {
        return unchanged;
    }

    ChangeVerdict {
        changed: true,
        diff_summary: Some(crate::diff::change_summary(
            previous_markdown.unwrap_or_default(),
            new_markdown,
        )),
        previous_hash: Some(previous_hash.to_string()),
        previous_http_status: if status_changed {
            previous_status
        } else {
            None
        },
    }
}

/// Compare a fresh read against what is stored.
///
/// Status counts as much as the body: a 200 that becomes a 404 with an identical-looking body
/// is a change, and calling it equal is the silent-failure mode the reference's comment names.
pub fn detect_change(
    store: &Store,
    url: &str,
    new_markdown: &str,
    new_http_status: Option<u16>,
) -> Result<ChangeVerdict, StoreError> {
    let (hash, status) = store.hash_and_status(url)?.unwrap_or((None, None));
    let previous_markdown = store.get_content(url)?.and_then(|row| row.markdown);
    Ok(compare_change(
        hash.as_deref(),
        status,
        previous_markdown.as_deref(),
        new_markdown,
        new_http_status,
    ))
}

/// A timestamp a `since` bound can be compared against, of the shape `datetime()` accepts.
pub fn since_now() -> String {
    timestamp::now()
}

/// Make user text safe for FTS5 without changing what it means.
///
/// A bare `MATCH` reads `-`, `*`, `:`, `(` and `"` as operators, so `rust -async` or an
/// unbalanced quote is a syntax error rather than a search. Terms that are already plain
/// words (or a trailing-`*` prefix) pass through; everything else is quoted. Reserved words
/// stay reserved, so a caller who wrote `foo OR bar` still means it.
///
/// This is deliberately **not** `find-similar`'s OR-of-terms: a cache query is AND-ed, so
/// `postgres replication` finds pages mentioning both, not pages mentioning either.
pub fn sanitize_fts_query(query: &str) -> String {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        return trimmed.to_string();
    }
    let reserved = ["AND", "OR", "NOT", "(", ")"];
    let mut tokens = Vec::new();
    for token in split_quoted(trimmed) {
        if token.starts_with('"') && token.ends_with('"') && token.len() >= 2 {
            tokens.push(token);
            continue;
        }
        if reserved.contains(&token.as_str()) {
            tokens.push(token);
            continue;
        }
        if is_plain_word(&token) {
            tokens.push(token);
            continue;
        }
        tokens.push(format!("\"{}\"", token.replace('"', "\"\"")));
    }
    tokens.join(" ")
}

/// Words `\w+\*?` matches: letters, digits, underscore, and at most a trailing `*`.
fn is_plain_word(token: &str) -> bool {
    let core = token.strip_suffix('*').unwrap_or(token);
    !core.is_empty() && core.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Split on whitespace, but keep a quoted run together — the reference's
/// `match(/"[^"]*"|\S+/g)`.
fn split_quoted(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for c in text.chars() {
        if c == '"' {
            in_quotes = !in_quotes;
            current.push(c);
            continue;
        }
        if !in_quotes && c.is_whitespace() {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(c);
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}
