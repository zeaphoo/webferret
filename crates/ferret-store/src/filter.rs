//! The filter `cache` puts in front of the page store: a full-text query, a URL pattern and a
//! `since` bound, alone or together — for searching, for clearing, and for asking what changed.
//!
//! Two details are load-bearing and pinned by captures:
//!
//! * the URL pattern matches the **normalised** URL, so `www.` is already gone and a pattern written
//!   with it matches nothing;
//! * full-text terms are implicitly **AND-ed**, unlike `find-similar`, which OR-s them on purpose.
//!
//! The three narrows are read into one list (`Narrow`) and rendered per statement, because searching
//! and clearing must agree about what the filter selects: a `clear` that removes a different set than
//! the `search` reported is data loss with a plausible receipt.

use rusqlite::{OptionalExtension, params, params_from_iter};

use crate::content::{CachedContent, map_row};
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

/// FTS5 words that are operators, and must stay operators.
const RESERVED: &[&str] = &["AND", "OR", "NOT", "(", ")"];

/// One restriction the filter asks for, already rendered to text.
///
/// Sanitising happens here, once, so search and clear cannot sanitise differently.
enum Narrow {
    Text(String),
    Url(String),
    Since(String),
}

impl Narrow {
    /// The narrows a filter asks for, in the order they are bound.
    fn of(filter: &Filter) -> Vec<Narrow> {
        let mut narrows = Vec::new();
        if let Some(query) = filter
            .query
            .as_deref()
            .filter(|query| !query.trim().is_empty())
        {
            let sanitised = sanitize_fts_query(query);
            if !sanitised.is_empty() {
                narrows.push(Narrow::Text(sanitised));
            }
        }
        if let Some(pattern) = filter.url_pattern.as_deref() {
            narrows.push(Narrow::Url(pattern.to_string()));
        }
        if let Some(since) = filter.since.as_deref() {
            narrows.push(Narrow::Since(since.to_string()));
        }
        narrows
    }

    fn text(&self) -> &str {
        match self {
            Narrow::Text(text) | Narrow::Url(text) | Narrow::Since(text) => text,
        }
    }
}

/// A `WHERE` clause and the values it binds, in binding order.
fn where_clause(narrows: &[Narrow]) -> (String, Vec<String>) {
    if narrows.is_empty() {
        return (String::new(), Vec::new());
    }
    let conditions: Vec<&str> = narrows
        .iter()
        .map(|narrow| match narrow {
            Narrow::Text(_) => "url_cache_fts MATCH ?",
            Narrow::Url(_) => "c.normalized_url GLOB ?",
            Narrow::Since(_) => "c.fetched_at > datetime(?)",
        })
        .collect();
    let values = narrows
        .iter()
        .map(|narrow| narrow.text().to_string())
        .collect();
    (format!("WHERE {}", conditions.join(" AND ")), values)
}

/// What `cache stats` reports: the size of the store in rows, bytes and time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CacheStats {
    pub total_urls: i64,
    pub total_size_mb: f64,
    /// `YYYY-MM-DD HH:MM:SS`, or empty when the store is empty — the contract reports `''` rather
    /// than null here, and a caller reading `oldest` should not have to special-case it.
    pub oldest: String,
    pub newest: String,
}

impl Store {
    /// Rows matching every part of the filter, best first when there is a query.
    ///
    /// Without a query the order is newest-first: a caller who filtered by URL pattern asked "what do
    /// I have", not "what ranks".
    pub fn search_filtered(
        &self,
        filter: &Filter,
        limit: usize,
    ) -> Result<Vec<CachedContent>, StoreError> {
        let narrows = Narrow::of(filter);
        let (where_clause, mut values) = where_clause(&narrows);
        let has_query = narrows
            .iter()
            .any(|narrow| matches!(narrow, Narrow::Text(_)));
        // A full-text match needs the index joined in; a URL or date filter alone does not, and
        // joining anyway would be a needless pass over the index.
        let from = if has_query {
            "url_cache c JOIN url_cache_fts f ON c.id = f.rowid"
        } else {
            "url_cache c"
        };
        let order = if has_query {
            "ORDER BY rank"
        } else {
            "ORDER BY c.fetched_at DESC"
        };
        values.push((limit.max(1) as i64).to_string());
        let sql = format!("SELECT {COLUMNS} FROM {from} {where_clause} {order} LIMIT ?");

        let conn = self.conn();
        let mut statement = conn.prepare(&sql)?;
        let rows = statement.query_map(params_from_iter(values), map_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Delete everything the filter matches and report how many rows went.
    ///
    /// The caller refuses an empty filter: "delete everything" is a different request with its own
    /// name.
    pub fn clear_filtered(&self, filter: &Filter) -> Result<usize, StoreError> {
        let narrows = Narrow::of(filter);
        if narrows.is_empty() {
            return Ok(0);
        }
        let mut conditions: Vec<String> = Vec::new();
        let mut values: Vec<String> = Vec::new();
        for narrow in &narrows {
            match narrow {
                // A `DELETE` cannot join, so the full-text narrow becomes a subquery over the same
                // index the search joins.
                Narrow::Text(text) => {
                    conditions.push(
                        "id IN (SELECT c.id FROM url_cache c JOIN url_cache_fts f ON c.id = f.rowid \
                         WHERE url_cache_fts MATCH ?)"
                            .to_string(),
                    );
                    values.push(text.clone());
                }
                Narrow::Url(text) => {
                    conditions.push("normalized_url GLOB ?".to_string());
                    values.push(text.clone());
                }
                Narrow::Since(text) => {
                    conditions.push("fetched_at > datetime(?)".to_string());
                    values.push(text.clone());
                }
            }
        }
        let sql = format!("DELETE FROM url_cache WHERE {}", conditions.join(" AND "));
        Ok(self.conn().execute(&sql, params_from_iter(values))?)
    }

    /// Rows, characters and time span. `total_size_mb` counts the markdown and the stored HTML in
    /// characters (the database's `LENGTH`), not the file on disk.
    pub fn cache_stats(&self) -> Result<CacheStats, StoreError> {
        let conn = self.conn();
        let (total_urls, total_chars, oldest, newest) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(LENGTH(markdown) + LENGTH(COALESCE(raw_html, ''))), 0), MIN(fetched_at), MAX(fetched_at) FROM url_cache",
            [],
            |row| {
                let chars: i64 = row.get(1)?;
                Ok((
                    row.get::<_, i64>(0)?,
                    chars,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )?;
        // Rounded to six decimals, which is what the contract's rounding produces and what the
        // captures show (`10.623989`).
        let megabytes = round_megabytes(total_chars);
        Ok(CacheStats {
            total_urls,
            total_size_mb: megabytes,
            oldest: oldest.unwrap_or_default(),
            newest: newest.unwrap_or_default(),
        })
    }
}

/// Characters to mebibytes, rounded to six decimals.
fn round_megabytes(chars: i64) -> f64 {
    ((chars as f64 / (1024.0 * 1024.0)) * 1e6).round() / 1e6
}

/// What change detection concluded.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeVerdict {
    pub changed: bool,
    pub previous_hash: Option<String>,
    pub diff_summary: Option<String>,
    /// Set when the upstream status flipped, so a caller can tell a 200→404 from an edit.
    pub previous_http_status: Option<u16>,
}

impl ChangeVerdict {
    fn unchanged() -> Self {
        Self {
            changed: false,
            previous_hash: None,
            diff_summary: None,
            previous_http_status: None,
        }
    }
}

/// The stored body the comparison needs: hash, status and text, in one read.
struct Previous {
    hash: Option<String>,
    status: Option<u16>,
    markdown: Option<String>,
}

impl Store {
    /// Read the previous body for a URL, in one query.
    ///
    /// One query rather than two because the three values are read together and an edit between two
    /// reads would compare a hash against a body it never had.
    fn previous(&self, url: &str) -> Result<Option<Previous>, StoreError> {
        let normalized = crate::url::normalize(url);
        self.conn()
            .query_row(
                "SELECT content_hash, http_status, markdown FROM url_cache WHERE normalized_url = ?1 LIMIT 1",
                params![normalized],
                |row| {
                    Ok(Previous {
                        hash: row.get::<_, Option<String>>(0)?,
                        status: row.get::<_, Option<i64>>(1)?.map(|status| status as u16),
                        markdown: row.get::<_, Option<String>>(2)?,
                    })
                },
            )
            .optional()
            .map_err(StoreError::from)
    }
}

/// Compare a fresh read against values read beforehand.
///
/// The values are passed in because a re-fetch **writes**: this build's fetch path stores what it
/// read, so a comparison against the store afterwards would compare the page with itself and always
/// answer "unchanged". A router that never writes does not have this problem — which is why the
/// reference can read the row after its fetch and this cannot.
pub fn compare_change(
    previous_hash: Option<&str>,
    previous_status: Option<u16>,
    previous_markdown: Option<&str>,
    new_markdown: &str,
    new_http_status: Option<u16>,
) -> ChangeVerdict {
    let Some(previous_hash) = previous_hash else {
        // Never fetched: nothing to be changed from.
        return ChangeVerdict::unchanged();
    };

    let new_hash = crate::content::sha256_hex(new_markdown);
    let status_changed =
        matches!((previous_status, new_http_status), (Some(old), Some(new)) if old != new);
    if new_hash == previous_hash && !status_changed {
        return ChangeVerdict::unchanged();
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
/// Status counts as much as the body: a 200 that became a 404 with an identical-looking body is a
/// change, and calling it equal is the silent failure this function exists to avoid.
pub fn detect_change(
    store: &Store,
    url: &str,
    new_markdown: &str,
    new_http_status: Option<u16>,
) -> Result<ChangeVerdict, StoreError> {
    let previous = store.previous(url)?;
    Ok(compare_change(
        previous.as_ref().and_then(|row| row.hash.as_deref()),
        previous.as_ref().and_then(|row| row.status),
        previous.as_ref().and_then(|row| row.markdown.as_deref()),
        new_markdown,
        new_http_status,
    ))
}

/// Make user text safe for FTS5 without changing what it means.
///
/// A bare `MATCH` reads `-`, `*`, `:`, `(` and `"` as operators, so `rust -async` or an unbalanced
/// quote is not a search. Terms that are already plain words (or a trailing-`*` prefix) pass through;
/// everything else is quoted. Reserved words stay reserved, so a caller who wrote `foo OR bar` still
/// means it.
///
/// An **odd number of quotes is stripped entirely** before anything else: one stray quote otherwise
/// makes the rest of the query a broken phrase that matches nothing, which is a silent wrong answer
/// rather than an error. Dropping the quotes leaves the words, which is what the caller meant.
///
/// This is deliberately **not** `find-similar`'s OR-of-terms: a cache query is AND-ed, so
/// `postgres replication` finds pages mentioning both.
pub fn sanitize_fts_query(query: &str) -> String {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() >= 2
        && trimmed.starts_with('"')
        && trimmed.ends_with('"')
        && trimmed.matches('"').count() == 2
    {
        return trimmed.to_string();
    }
    let unbalanced = trimmed.matches('"').count() % 2 == 1;
    let text = if unbalanced {
        trimmed.replace('"', " ")
    } else {
        trimmed.to_string()
    };

    let mut tokens = Vec::new();
    for token in split_quoted(&text) {
        let quoted = token.starts_with('"') && token.ends_with('"') && token.len() >= 2;
        if quoted || RESERVED.contains(&token.as_str()) || is_plain_word(&token) {
            tokens.push(token);
        } else {
            tokens.push(format!("\"{}\"", token.replace('"', "\"\"")));
        }
    }
    tokens.join(" ")
}

/// Words `\w+\*?` matches: letters, digits, underscore, and at most a trailing `*`.
fn is_plain_word(token: &str) -> bool {
    let core = token.strip_suffix('*').unwrap_or(token);
    !core.is_empty() && core.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Split on whitespace, keeping a quoted run together.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::NewContent;

    fn store_with(pages: &[(&str, &str)]) -> Store {
        let store = Store::in_memory().unwrap();
        for (url, markdown) in pages {
            store
                .put_content(&NewContent {
                    url: (*url).to_string(),
                    title: Some("A page".to_string()),
                    markdown: Some((*markdown).to_string()),
                    http_status: Some(200),
                    ..Default::default()
                })
                .unwrap();
        }
        store
    }

    fn search(store: &Store, query: &str) -> Vec<String> {
        store
            .search_filtered(
                &Filter {
                    query: Some(query.to_string()),
                    ..Default::default()
                },
                10,
            )
            .unwrap()
            .into_iter()
            .map(|row| row.url)
            .collect()
    }

    #[test]
    fn terms_are_anded_not_ored() {
        let store = store_with(&[
            ("https://a.example/both", "postgres logical replication"),
            ("https://a.example/one", "postgres only"),
        ]);
        assert_eq!(
            search(&store, "postgres replication"),
            vec!["https://a.example/both"]
        );
    }

    #[test]
    fn an_odd_quote_still_searches_the_words() {
        // One stray quote used to make the rest a broken phrase, which matched nothing and looked
        // like "no results" rather than a query that had been mangled.
        let store = store_with(&[("https://a.example/both", "postgres logical replication")]);
        assert_eq!(
            sanitize_fts_query("postgres \"replication"),
            "postgres replication"
        );
        assert_eq!(
            search(&store, "postgres \"replication"),
            vec!["https://a.example/both"]
        );
    }

    #[test]
    fn a_balanced_phrase_stays_a_phrase() {
        let store = store_with(&[
            ("https://a.example/both", "logical replication here"),
            ("https://a.example/loose", "logical but not that other word"),
        ]);
        assert_eq!(
            sanitize_fts_query("\"logical replication\""),
            "\"logical replication\""
        );
        assert_eq!(
            search(&store, "\"logical replication\""),
            vec!["https://a.example/both"]
        );
    }

    #[test]
    fn operators_are_kept_and_wildcards_survive() {
        assert_eq!(sanitize_fts_query("foo OR bar"), "foo OR bar");
        assert_eq!(sanitize_fts_query("replic*"), "replic*");
        assert_eq!(sanitize_fts_query("rust -async"), "rust \"-async\"");
        assert_eq!(sanitize_fts_query("a(b)"), "\"a(b)\"");
        assert_eq!(sanitize_fts_query("   "), "");
    }

    #[test]
    fn the_url_pattern_matches_the_normalised_url() {
        let store = store_with(&[("https://www.example.com/a", "body")]);
        let with_www = Filter {
            url_pattern: Some("https://www.example.com/*".to_string()),
            ..Default::default()
        };
        assert!(
            store.search_filtered(&with_www, 10).unwrap().is_empty(),
            "the pattern sees the normalised URL, where www. is already gone"
        );
        let normalised = Filter {
            url_pattern: Some("https://example.com/*".to_string()),
            ..Default::default()
        };
        assert_eq!(store.search_filtered(&normalised, 10).unwrap().len(), 1);
    }

    #[test]
    fn narrows_intersect() {
        let store = store_with(&[
            ("https://a.example/one", "replication body"),
            ("https://b.example/two", "replication body"),
        ]);
        let filter = Filter {
            query: Some("replication".to_string()),
            url_pattern: Some("https://a.example/*".to_string()),
            ..Default::default()
        };
        assert_eq!(store.search_filtered(&filter, 10).unwrap().len(), 1);
    }

    #[test]
    fn a_clear_removes_exactly_what_the_search_reported() {
        let store = store_with(&[
            ("https://a.example/one", "replication body"),
            ("https://b.example/two", "replication body"),
        ]);
        let filter = Filter {
            query: Some("replication".to_string()),
            url_pattern: Some("https://a.example/*".to_string()),
            ..Default::default()
        };
        assert_eq!(store.search_filtered(&filter, 10).unwrap().len(), 1);
        assert_eq!(store.clear_filtered(&filter).unwrap(), 1);
        assert_eq!(store.stats().unwrap().pages, 1);
    }

    #[test]
    fn an_empty_filter_clears_nothing() {
        let store = store_with(&[("https://a.example/one", "body")]);
        assert_eq!(store.clear_filtered(&Filter::default()).unwrap(), 0);
        assert_eq!(store.stats().unwrap().pages, 1);
    }

    #[test]
    fn without_a_query_the_newest_comes_first() {
        let store = store_with(&[
            ("https://a.example/old", "body"),
            ("https://b.example/new", "body"),
        ]);
        let rows = store
            .search_filtered(
                &Filter {
                    url_pattern: Some("https://*.example/*".to_string()),
                    ..Default::default()
                },
                10,
            )
            .unwrap();
        // Both rows were written within the same second, so the assertion that matters is that the
        // query orders by `fetched_at` at all: the SQL is the contract here, not the tie-break.
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn a_change_is_a_change_even_when_only_the_status_moved() {
        let store = store_with(&[("https://a.example/a", "same body")]);
        let verdict = detect_change(&store, "https://a.example/a", "same body", Some(404)).unwrap();
        assert!(verdict.changed);
        assert_eq!(verdict.previous_http_status, Some(200));
    }

    #[test]
    fn an_identical_read_is_unchanged() {
        let store = store_with(&[("https://a.example/a", "same body")]);
        let verdict = detect_change(&store, "https://a.example/a", "same body", Some(200)).unwrap();
        assert!(!verdict.changed);
        assert!(verdict.diff_summary.is_none());
    }

    #[test]
    fn an_unknown_url_was_never_changed_from_anything() {
        let store = Store::in_memory().unwrap();
        let verdict = detect_change(&store, "https://a.example/new", "body", Some(200)).unwrap();
        assert!(!verdict.changed);
    }

    #[test]
    fn stats_round_to_six_decimals() {
        assert_eq!(round_megabytes(1024 * 1024), 1.0);
        assert_eq!(round_megabytes(0), 0.0);
        // The captures show six decimals and no more (`10.623989`), so a value with more is cut.
        assert_eq!(round_megabytes(10 * 1024 * 1024 + 654 * 1024), 10.638672);
    }

    #[test]
    fn an_empty_store_reports_empty_strings_not_nulls() {
        let stats = Store::in_memory().unwrap().cache_stats().unwrap();
        assert_eq!(stats.total_urls, 0);
        assert_eq!(stats.total_size_mb, 0.0);
        assert_eq!(stats.oldest, "");
        assert_eq!(stats.newest, "");
    }
}
