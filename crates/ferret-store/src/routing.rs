//! Per-domain routing memory: `domain_routing`.
//!
//! The table is the reference's, including the TLS columns. It records what this install has
//! *observed* about a host — not what some list says about it — so a domain that needed the browser
//! once does not pay two failed rungs again, and a domain where the impersonating client worked is
//! tried there first.
//!
//! Two rules keep the memory honest:
//!
//! 1. **Evidence, not escalation.** `prefer_playwright` is set only after the browser actually served
//!    the page. A challenge that escalated and then failed proves the wall exists, not that a browser
//!    clears it.
//! 2. **It expires.** A row older than [`FRESH_DAYS`] is ignored, so a host that hardened once and
//!    relaxed later is given a plain read again. Without that, one Cloudflare day would pin a domain
//!    to the browser forever.
//!
//! The table is optional in every sense: `cache_enabled=false` disables it, and a store that will
//! not open degrades to the stateless ladder.

use rusqlite::{OptionalExtension, params};

use crate::{Store, StoreError};

/// How long one observation is trusted.
pub const FRESH_DAYS: i64 = 7;

/// What this install has learned about one domain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainRouting {
    pub domain: String,
    /// The browser served this domain when the cheaper rungs did not.
    pub prefer_playwright: bool,
    /// The impersonating client served this domain when plain HTTP did not.
    pub prefer_tls: bool,
    /// Consecutive observed blocks at the HTTP rung.
    pub http_failures: i64,
    /// Successful TLS impersonations, for promotion at the configured threshold.
    pub tls_successes: i64,
    pub last_updated: Option<String>,
}

impl DomainRouting {
    /// Nothing worth acting on.
    pub fn is_empty(&self) -> bool {
        !self.prefer_playwright && !self.prefer_tls
    }
}

impl Store {
    /// The fresh routing row for a domain, if any.
    ///
    /// A stale row is not returned: the caller's ladder then starts at the cheap rung, which is the
    /// point of the TTL.
    pub fn routing(&self, domain: &str) -> Result<Option<DomainRouting>, StoreError> {
        let row = self
            .conn()
            .query_row(
                "SELECT domain,
                        coalesce(prefer_playwright, 0),
                        coalesce(prefer_tls_impersonation, 0),
                        coalesce(http_failures, 0),
                        coalesce(tls_success_count, 0),
                        last_updated
                 FROM domain_routing
                 WHERE domain = ?1
                   AND (last_updated IS NULL OR last_updated >= datetime('now', ?2))",
                params![domain, format!("-{FRESH_DAYS} days")],
                |row| {
                    Ok(DomainRouting {
                        domain: row.get(0)?,
                        prefer_playwright: row.get::<_, i64>(1)? != 0,
                        prefer_tls: row.get::<_, i64>(2)? != 0,
                        http_failures: row.get(3)?,
                        tls_successes: row.get(4)?,
                        last_updated: row.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// Record that the HTTP rung served this domain.
    pub fn record_http_ok(&self, domain: &str) -> Result<(), StoreError> {
        self.conn().execute(
            "INSERT INTO domain_routing (domain, http_failures, last_updated)
             VALUES (?1, 0, datetime('now'))
             ON CONFLICT(domain) DO UPDATE SET
                 http_failures = 0,
                 last_updated = datetime('now')",
            [domain],
        )?;
        Ok(())
    }

    /// Record that the HTTP rung was blocked by a bot wall.
    ///
    /// Returns the new consecutive-failure count, so the caller can decide whether to mark the domain
    /// for the browser.
    pub fn record_http_blocked(&self, domain: &str) -> Result<i64, StoreError> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO domain_routing (domain, http_failures, last_updated)
             VALUES (?1, 1, datetime('now'))
             ON CONFLICT(domain) DO UPDATE SET
                 http_failures = coalesce(domain_routing.http_failures, 0) + 1,
                 last_updated = datetime('now')",
            [domain],
        )?;
        let failures: i64 = conn.query_row(
            "SELECT coalesce(http_failures, 0) FROM domain_routing WHERE domain = ?1",
            [domain],
            |row| row.get(0),
        )?;
        Ok(failures)
    }

    /// Remember that a browser served this domain where a cheaper rung did not.
    pub fn mark_prefer_playwright(&self, domain: &str, prefer: bool) -> Result<(), StoreError> {
        self.conn().execute(
            "INSERT INTO domain_routing (domain, prefer_playwright, last_updated)
             VALUES (?1, ?2, datetime('now'))
             ON CONFLICT(domain) DO UPDATE SET
                 prefer_playwright = ?2,
                 last_updated = datetime('now')",
            params![domain, i64::from(prefer)],
        )?;
        Ok(())
    }

    /// Record one success of the impersonating client, promoting the domain at `threshold`.
    ///
    /// Returns whether the domain is now marked TLS-first.
    pub fn record_tls_success(&self, domain: &str, threshold: i64) -> Result<bool, StoreError> {
        let threshold = threshold.max(1);
        let conn = self.conn();
        conn.execute(
            "INSERT INTO domain_routing
                 (domain, tls_success_count, prefer_tls_impersonation, last_updated)
             VALUES (?1, 1, ?2, datetime('now'))
             ON CONFLICT(domain) DO UPDATE SET
                 tls_success_count = coalesce(domain_routing.tls_success_count, 0) + 1,
                 prefer_tls_impersonation = CASE
                     WHEN coalesce(domain_routing.tls_success_count, 0) + 1 >= ?3 THEN 1
                     ELSE coalesce(domain_routing.prefer_tls_impersonation, 0)
                 END,
                 last_updated = datetime('now')",
            params![domain, i64::from(threshold <= 1), threshold],
        )?;
        let prefer: i64 = conn.query_row(
            "SELECT coalesce(prefer_tls_impersonation, 0) FROM domain_routing WHERE domain = ?1",
            [domain],
            |row| row.get(0),
        )?;
        Ok(prefer != 0)
    }

    /// Forget what is known about a domain. Used by tests and by a caller that wants a clean slate.
    pub fn forget_routing(&self, domain: &str) -> Result<bool, StoreError> {
        let removed = self
            .conn()
            .execute("DELETE FROM domain_routing WHERE domain = ?1", [domain])?;
        Ok(removed > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::in_memory().expect("store")
    }

    #[test]
    fn an_unknown_domain_has_no_row() {
        assert_eq!(store().routing("example.com").unwrap(), None);
    }

    #[test]
    fn blocking_a_domain_counts_consecutively_and_success_resets() {
        let store = store();
        assert_eq!(store.record_http_blocked("example.com").unwrap(), 1);
        assert_eq!(store.record_http_blocked("example.com").unwrap(), 2);
        let row = store.routing("example.com").unwrap().expect("row");
        assert_eq!(row.http_failures, 2);
        assert!(!row.prefer_playwright);

        store.record_http_ok("example.com").unwrap();
        assert_eq!(
            store.routing("example.com").unwrap().unwrap().http_failures,
            0
        );
    }

    #[test]
    fn the_browser_mark_is_evidence_based_and_reversible() {
        let store = store();
        store
            .mark_prefer_playwright("blocked.example", true)
            .unwrap();
        assert!(
            store
                .routing("blocked.example")
                .unwrap()
                .expect("row")
                .prefer_playwright
        );
        store
            .mark_prefer_playwright("blocked.example", false)
            .unwrap();
        assert!(
            !store
                .routing("blocked.example")
                .unwrap()
                .expect("row")
                .prefer_playwright
        );
    }

    #[test]
    fn tls_promotes_only_at_the_threshold() {
        let store = store();
        assert!(!store.record_tls_success("t.example", 3).unwrap());
        assert!(!store.record_tls_success("t.example", 3).unwrap());
        let row = store.routing("t.example").unwrap().expect("row");
        assert_eq!(row.tls_successes, 2);
        assert!(!row.prefer_tls);
        assert!(store.record_tls_success("t.example", 3).unwrap());
        let row = store.routing("t.example").unwrap().expect("row");
        assert!(row.prefer_tls);
        assert_eq!(row.tls_successes, 3);
    }

    /// The TTL is what keeps one bad day from pinning a domain to the browser forever.
    #[test]
    fn a_stale_row_is_ignored() {
        let store = store();
        store.mark_prefer_playwright("old.example", true).unwrap();
        store
            .conn()
            .execute(
                "UPDATE domain_routing SET last_updated = datetime('now', '-30 days')",
                [],
            )
            .unwrap();
        assert_eq!(store.routing("old.example").unwrap(), None);
    }

    #[test]
    fn forgetting_a_domain_removes_its_row() {
        let store = store();
        store.mark_prefer_playwright("gone.example", true).unwrap();
        assert!(store.forget_routing("gone.example").unwrap());
        assert!(!store.forget_routing("gone.example").unwrap());
        assert_eq!(store.routing("gone.example").unwrap(), None);
    }
}
