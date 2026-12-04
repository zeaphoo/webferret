//! Answer sets: the `search_cache` table.
//!
//! A cached answer is not just results — it is the *verdict* that was reached when the
//! answer was captured. A run that came back degraded must not replay as a success,
//! because a caller reading `status: "ok"` cannot tell that nothing was really asked.

use rusqlite::{OptionalExtension, params};

use crate::content::sha256_hex;
use crate::timestamp;
use crate::{Store, StoreError};

/// A stored answer.
///
/// The columns are exactly the reference's, and that is a constraint rather than a
/// choice: `results` holds the bare serialized array, because a reference reading this
/// directory parses that column as an array and nothing else.
///
/// There is deliberately no stored `status`. The reference does not store one either —
/// on a cache hit its engine telemetry is absent, so it recomputes the status from the
/// results it served, and a run that was `partial` when it was captured replays as `ok`.
/// Storing the original verdict would make this implementation disagree with the other
/// one about the same row, and the requirement is interoperability, not better
/// intentions. The consequence is recorded in the change's design.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedAnswer {
    /// The query as it was first asked, which is what a replay reports.
    pub query: String,
    /// Serialized results, exactly as they went out.
    pub results: String,
    /// Serialized engine list.
    pub engines_used: String,
    /// `YYYY-MM-DD HH:MM:SS`, UTC.
    pub searched_at: String,
    pub expires_at: Option<String>,
}

/// An answer to store.
#[derive(Debug, Clone)]
pub struct NewAnswer {
    pub query: String,
    pub results: String,
    pub engines_used: String,
}

impl Store {
    /// Store an answer, replacing any previous one for the same query.
    ///
    /// The cache key is the lowercased, trimmed query, hashed with SHA-256 exactly as
    /// the reference hashes it, so a directory written by either reader answers the
    /// other's repeated query.
    pub fn put_search(&self, answer: &NewAnswer) -> Result<(), StoreError> {
        let key = search_key(&answer.query);
        let now = timestamp::now();
        let expires = timestamp::now_plus(self.ttl().search_seconds);

        self.conn().execute(
            "INSERT OR REPLACE INTO search_cache (query, query_hash, results, engines_used, searched_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![answer.query, key, answer.results, answer.engines_used, now, expires],
        )?;
        Ok(())
    }

    /// Read an answer for a query, if one is stored and not expired.
    pub fn get_search(&self, query: &str) -> Result<Option<CachedAnswer>, StoreError> {
        let key = search_key(query);
        let row: Option<(String, String, String, String, Option<String>)> = self
            .conn()
            .query_row(
                "SELECT query, results, engines_used, searched_at, expires_at FROM search_cache WHERE query_hash = ?1 LIMIT 1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;

        let Some((query, results, engines_used, searched_at, expires_at)) = row else {
            return Ok(None);
        };
        if expires_at.as_deref().is_some_and(timestamp::is_expired) {
            return Ok(None);
        }
        Ok(Some(CachedAnswer {
            query,
            results,
            engines_used,
            searched_at,
            expires_at,
        }))
    }

    /// How many answers are stored, and how many are expired.
    pub fn answer_counts(&self) -> Result<(i64, i64), StoreError> {
        let total: i64 = self
            .conn()
            .query_row("SELECT count(*) FROM search_cache", [], |r| r.get(0))?;
        let now = timestamp::now();
        let expired: i64 = self.conn().query_row(
            "SELECT count(*) FROM search_cache WHERE expires_at IS NOT NULL AND expires_at < ?1",
            params![now],
            |r| r.get(0),
        )?;
        Ok((total, expired))
    }

    pub fn delete_search(&self, query: &str) -> Result<usize, StoreError> {
        Ok(self.conn().execute(
            "DELETE FROM search_cache WHERE query_hash = ?1",
            params![search_key(query)],
        )?)
    }

    pub fn delete_all_answers(&self) -> Result<usize, StoreError> {
        Ok(self.conn().execute("DELETE FROM search_cache", [])?)
    }
}

/// The query key: lowercased, trimmed, hashed.
///
/// The reference does exactly this, and its `query` column keeps the original spelling
/// so a replay can report the query that was actually asked.
fn search_key(query: &str) -> String {
    sha256_hex(&query.trim().to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    fn answer(query: &str) -> NewAnswer {
        NewAnswer {
            query: query.to_string(),
            results: r#"[{"title":"a","url":"https://example.com/a"}]"#.to_string(),
            engines_used: r#"["bing"]"#.to_string(),
        }
    }

    #[test]
    fn a_search_answer_round_trips() {
        let s = Store::in_memory().unwrap();
        s.put_search(&answer("rust async")).unwrap();
        let read = s.get_search("rust async").unwrap().unwrap();
        assert_eq!(read.query, "rust async");
        assert_eq!(
            read.results,
            r#"[{"title":"a","url":"https://example.com/a"}]"#
        );
        assert_eq!(read.engines_used, r#"["bing"]"#);
    }

    /// The column holds a bare array, because that is what the other implementation
    /// parses. An envelope here would make a shared directory unreadable.
    #[test]
    fn the_results_column_is_a_bare_array() {
        let s = Store::in_memory().unwrap();
        s.put_search(&answer("q")).unwrap();
        let raw: String = s
            .conn()
            .query_row("SELECT results FROM search_cache", [], |r| r.get(0))
            .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        assert!(parsed.is_array(), "{raw}");
    }

    #[test]
    fn case_and_padding_do_not_defeat_the_search_cache() {
        let s = Store::in_memory().unwrap();
        s.put_search(&answer("Rust Async")).unwrap();
        assert!(s.get_search("rust async").unwrap().is_some());
        assert!(s.get_search("  RUST ASYNC  ").unwrap().is_some());
        // ...and the stored spelling is the one that was asked first.
        assert_eq!(
            s.get_search("rust async").unwrap().unwrap().query,
            "Rust Async"
        );
    }

    /// The key is the lowercased *trimmed* query, so whitespace inside it is
    /// significant. Faithful to the reference, and a caller who retypes a query with two
    /// spaces gets a second row rather than a hit — which is the safer direction to be
    /// wrong in: a miss costs a search, a wrong hit costs a wrong answer.
    #[test]
    fn inner_whitespace_is_part_of_the_key() {
        let s = Store::in_memory().unwrap();
        s.put_search(&answer("rust async")).unwrap();
        assert!(s.get_search("rust  async").unwrap().is_none());
    }

    #[test]
    fn a_repeated_query_replaces_its_answer() {
        let s = Store::in_memory().unwrap();
        s.put_search(&answer("q")).unwrap();
        let mut second = answer("q");
        second.results = "[]".to_string();
        s.put_search(&second).unwrap();
        assert_eq!(s.get_search("q").unwrap().unwrap().results, "[]");
        assert_eq!(s.answer_counts().unwrap().0, 1);
    }

    #[test]
    fn an_expired_answer_is_a_miss() {
        use crate::Ttl;
        let s = Store::in_memory_with(Ttl {
            content_seconds: 0,
            search_seconds: 0,
        })
        .unwrap();
        s.put_search(&answer("q")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert!(s.get_search("q").unwrap().is_none());
        // Still present on disk, so `cache stats` can explain why nothing is served.
        assert_eq!(s.answer_counts().unwrap().0, 1);
    }

    #[test]
    fn deleting_reports_what_it_removed() {
        let s = Store::in_memory().unwrap();
        s.put_search(&answer("a")).unwrap();
        s.put_search(&answer("b")).unwrap();
        assert_eq!(s.delete_search("a").unwrap(), 1);
        assert_eq!(s.answer_counts().unwrap().0, 1);
        assert_eq!(s.delete_all_answers().unwrap(), 1);
        assert_eq!(s.answer_counts().unwrap().0, 0);
    }
}
