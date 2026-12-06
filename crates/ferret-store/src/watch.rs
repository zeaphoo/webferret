//! Watched URLs: the `watch_jobs` table.
//!
//! Behaviour is specified in `docs/spec/watch.md` §1. Two details decide whether a directory written by
//! another implementation can be read here, and both are the kind that fail silently:
//!
//! * **The id is a hash of the job's identity**, not a counter: `sha256(url \0 interval \0 selector)`
//!   with NUL separators. A space-separated key produces a *different* id for the same job, so a
//!   shared table quietly holds two rows for one watched URL — and nothing errors, because both rows
//!   are valid.
//! * **`staleness_seconds` is derived on read**, never stored. It is a function of "now", and a
//!   stored copy would be a number that was true when it was written.

use rusqlite::{OptionalExtension, params};

use crate::{Store, StoreError};

/// Where a job stands.
///
/// `Errored` is written when a stored row's status cannot be read back — the column is TEXT and a
/// row may be older than this build's vocabulary. Reporting such a row as `Active` would schedule
/// checks against a job whose state nobody understands; `Errored` stops the scheduler without
/// deleting anything, which is the recoverable choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Active,
    Paused,
    Errored,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Errored => "errored",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "active" => Some(Self::Active),
            "paused" => Some(Self::Paused),
            "errored" => Some(Self::Errored),
            _ => None,
        }
    }
}

/// A watched URL, as the wire reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct WatchJob {
    pub id: String,
    pub url: String,
    pub interval_seconds: i64,
    pub selector: Option<String>,
    /// Milliseconds since the epoch, UTC — the same unit another implementation stores, so a shared
    /// row reads the same in both.
    pub last_check_at: Option<i64>,
    pub last_content_hash: Option<String>,
    pub status: JobStatus,
    pub notification: String,
    pub created_at: i64,
    /// How overdue the next check is: positive when it is late, negative when it is not due yet.
    pub staleness_seconds: i64,
}

/// What to create.
#[derive(Debug, Clone)]
pub struct NewJob {
    pub url: String,
    pub interval_seconds: i64,
    pub selector: Option<String>,
    pub notification: String,
}

/// The deterministic id — and therefore the idempotency key.
///
/// Hash of `url \0 interval \0 selector`. Both halves of that construction were learned by having
/// another implementation read this table: a space separator and a raw (unhashed) key each produced
/// ids that were valid and different, so `watch add` twice made two jobs and neither side could see
/// the other's.
pub fn fingerprint(url: &str, interval_seconds: i64, selector: Option<&str>) -> String {
    // NUL is the separator because it cannot occur in a URL or a CSS selector, so there is exactly
    // one way to spell any (url, interval, selector) triple.
    let key = format!("{url}\0{interval_seconds}\0{}", selector.unwrap_or(""));
    crate::content::sha256_hex(&key)
}

const COLUMNS: &str = "id, url, interval_seconds, selector, last_check_at, last_content_hash, \
                       status, notification, created_at";

/// One row, before the clock is applied to it.
///
/// Splitting the read from the arithmetic is what makes `staleness_seconds` obviously derived: the
/// row has no such column, and the only place the number exists is [`Row::to_job`].
struct Row {
    id: String,
    url: String,
    interval_seconds: i64,
    selector: Option<String>,
    last_check_at: Option<i64>,
    last_content_hash: Option<String>,
    status: JobStatus,
    notification: String,
    created_at: i64,
}

impl Row {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let raw_status: String = row.get(6)?;
        let status = JobStatus::parse(&raw_status).unwrap_or_else(|| {
            tracing::warn!(
                status = %raw_status,
                job = %row.get::<_, String>(0).unwrap_or_default(),
                "unrecognised job status in the store; reporting `errored` so it stops being \
                 scheduled"
            );
            JobStatus::Errored
        });
        Ok(Self {
            id: row.get(0)?,
            url: row.get(1)?,
            interval_seconds: row.get(2)?,
            selector: row.get(3)?,
            last_check_at: row.get(4)?,
            last_content_hash: row.get(5)?,
            status,
            notification: row.get(7)?,
            created_at: row.get(8)?,
        })
    }

    /// When this job is next due, in milliseconds since the epoch.
    fn due_at_ms(&self) -> i64 {
        // A job that has never run is due one interval after it was *created*, so a fresh job does
        // not fire on the very next tool call.
        let anchor = self.last_check_at.unwrap_or(self.created_at);
        anchor + self.interval_seconds * 1000
    }

    fn to_job(&self, now_ms: i64) -> WatchJob {
        WatchJob {
            id: self.id.clone(),
            url: self.url.clone(),
            interval_seconds: self.interval_seconds,
            selector: self.selector.clone(),
            last_check_at: self.last_check_at,
            last_content_hash: self.last_content_hash.clone(),
            status: self.status,
            notification: self.notification.clone(),
            created_at: self.created_at,
            // Floored: a stale job's number must not look like a fraction of a second.
            staleness_seconds: (now_ms - self.due_at_ms()).div_euclid(1000),
        }
    }
}

/// Milliseconds now — the one clock this module and its callers share.
pub fn clock_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl Store {
    /// Create a job, or return the one this triple already identifies.
    ///
    /// Idempotency is by fingerprint, not by URL: changing the interval makes a different job, and
    /// that is deliberate — "check hourly" and "check daily" are two intentions, not one with an
    /// edit.
    pub fn create_job(&self, job: &NewJob) -> Result<WatchJob, StoreError> {
        let id = fingerprint(&job.url, job.interval_seconds, job.selector.as_deref());
        if let Some(existing) = self.get_job(&id)? {
            return Ok(existing);
        }
        self.conn().execute(
            "INSERT INTO watch_jobs (id, url, interval_seconds, selector, last_check_at, \
                                     last_content_hash, status, notification, created_at) \
             VALUES (?1,?2,?3,?4,NULL,NULL,'active',?5,?6)",
            params![
                id,
                job.url,
                job.interval_seconds,
                job.selector,
                job.notification,
                clock_ms()
            ],
        )?;
        self.get_job(&id)?.ok_or_else(|| {
            StoreError::Query(format!(
                "the job {id} was written and could not be read back"
            ))
        })
    }

    /// Every job, oldest first.
    pub fn list_jobs(&self) -> Result<Vec<WatchJob>, StoreError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM watch_jobs ORDER BY created_at ASC"
        ))?;
        let now = clock_ms();
        let rows = stmt.query_map([], |row| Ok(Row::read(row)?.to_job(now)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_job(&self, id: &str) -> Result<Option<WatchJob>, StoreError> {
        let conn = self.conn();
        let now = clock_ms();
        conn.query_row(
            &format!("SELECT {COLUMNS} FROM watch_jobs WHERE id = ?1"),
            params![id],
            |row| Ok(Row::read(row)?.to_job(now)),
        )
        .optional()
        .map_err(StoreError::from)
    }

    pub fn delete_job(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self
            .conn()
            .execute("DELETE FROM watch_jobs WHERE id = ?1", params![id])?
            > 0)
    }

    /// Flip a job's status. `None` means there was no such job.
    pub fn set_job_status(
        &self,
        id: &str,
        status: JobStatus,
    ) -> Result<Option<WatchJob>, StoreError> {
        let changed = self.conn().execute(
            "UPDATE watch_jobs SET status = ?1 WHERE id = ?2",
            params![status.as_str(), id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_job(id)
    }

    /// Record that a check ran: when, and what the body hashed to.
    ///
    /// Called on failure too, with the previous hash passed through unchanged. A job whose check
    /// keeps failing must still advance its clock, or every subsequent tool call retries it.
    pub fn record_check(
        &self,
        id: &str,
        checked_at_ms: i64,
        content_hash: &str,
    ) -> Result<Option<WatchJob>, StoreError> {
        let changed = self.conn().execute(
            "UPDATE watch_jobs SET last_check_at = ?1, last_content_hash = ?2 WHERE id = ?3",
            params![checked_at_ms, content_hash, id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_job(id)
    }

    /// Active jobs whose next check is due.
    ///
    /// The due-at expression appears twice because SQLite cannot reference a select alias in a
    /// `WHERE`, and doing the arithmetic in Rust would mean loading every row to filter it.
    pub fn overdue_jobs(&self, now: i64) -> Result<Vec<WatchJob>, StoreError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM watch_jobs
              WHERE status = 'active'
                AND (
                  (last_check_at IS NULL AND created_at + (interval_seconds * 1000) <= ?1)
                  OR (last_check_at IS NOT NULL AND last_check_at + (interval_seconds * 1000) <= ?1)
                )
              ORDER BY created_at ASC"
        ))?;
        let rows = stmt.query_map(params![now], |row| Ok(Row::read(row)?.to_job(now)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::in_memory().expect("in-memory store")
    }

    fn new_job(url: &str, interval: i64) -> NewJob {
        NewJob {
            url: url.to_string(),
            interval_seconds: interval,
            selector: None,
            notification: "inline".to_string(),
        }
    }

    #[test]
    fn the_fingerprint_is_a_nul_separated_hash() {
        // The captured id for this triple. Asserted as a literal because a shared table depends on
        // it: a different construction is a valid id for the same job, which is the worst kind of
        // incompatibility.
        assert_eq!(
            fingerprint("https://example.com/watch-me", 120, None),
            "9fce2747f47064f13010858f83eaa85cc256236df280e9632e9042d3c7b06c83"
        );
        // And the separator matters: a space would hash differently, so it is not decoration.
        assert_ne!(
            fingerprint("https://example.com/a", 60, None),
            crate::content::sha256_hex("https://example.com/a 60 ")
        );
    }

    #[test]
    fn the_selector_is_part_of_the_identity() {
        let a = fingerprint("https://example.com/a", 60, None);
        let b = fingerprint("https://example.com/a", 60, Some("#main"));
        assert_ne!(a, b, "two selectors are two jobs");
    }

    #[test]
    fn creating_twice_returns_the_same_job_with_its_original_timestamp() {
        let store = store();
        let first = store
            .create_job(&new_job("https://example.com/a", 60))
            .unwrap();
        let second = store
            .create_job(&new_job("https://example.com/a", 60))
            .unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(first.created_at, second.created_at);
        assert_eq!(store.list_jobs().unwrap().len(), 1);
    }

    #[test]
    fn a_different_interval_is_a_different_job() {
        let store = store();
        store
            .create_job(&new_job("https://example.com/a", 60))
            .unwrap();
        store
            .create_job(&new_job("https://example.com/a", 120))
            .unwrap();
        assert_eq!(store.list_jobs().unwrap().len(), 2);
    }

    #[test]
    fn staleness_is_negative_before_the_first_interval_and_positive_after() {
        let store = store();
        let job = store
            .create_job(&new_job("https://example.com/a", 120))
            .unwrap();
        // Freshly created: due in two minutes, so roughly -120 seconds stale.
        assert!(
            (-121..=-119).contains(&job.staleness_seconds),
            "{}",
            job.staleness_seconds
        );
        // A check at `created_at` moves the due point one interval out from the check.
        store.record_check(&job.id, job.created_at, "hash").unwrap();
        let after = store.get_job(&job.id).unwrap().unwrap();
        assert!(
            (-121..=-119).contains(&after.staleness_seconds),
            "{}",
            after.staleness_seconds
        );
    }

    #[test]
    fn a_job_is_overdue_only_once_its_interval_has_elapsed() {
        let store = store();
        let job = store
            .create_job(&new_job("https://example.com/a", 60))
            .unwrap();
        assert!(
            store
                .overdue_jobs(job.created_at + 30_000)
                .unwrap()
                .is_empty(),
            "half an interval is not yet due"
        );
        assert_eq!(
            store.overdue_jobs(job.created_at + 61_000).unwrap().len(),
            1,
            "past the interval it is due"
        );
    }

    #[test]
    fn a_paused_job_is_never_overdue() {
        let store = store();
        let job = store
            .create_job(&new_job("https://example.com/a", 60))
            .unwrap();
        store.set_job_status(&job.id, JobStatus::Paused).unwrap();
        assert!(
            store
                .overdue_jobs(job.created_at + 600_000)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn an_unreadable_status_stops_the_job_rather_than_activating_it() {
        let store = store();
        let job = store
            .create_job(&new_job("https://example.com/a", 60))
            .unwrap();
        store
            .conn()
            .execute(
                "UPDATE watch_jobs SET status = 'vibing' WHERE id = ?1",
                params![job.id],
            )
            .unwrap();
        let read_back = store.get_job(&job.id).unwrap().unwrap();
        assert_eq!(
            read_back.status,
            JobStatus::Errored,
            "a status nobody understands must not be scheduled"
        );
        assert!(
            store
                .overdue_jobs(job.created_at + 600_000)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn deleting_removes_it_and_reports_whether_it_existed() {
        let store = store();
        let job = store
            .create_job(&new_job("https://example.com/a", 60))
            .unwrap();
        assert!(store.delete_job(&job.id).unwrap());
        assert!(!store.delete_job(&job.id).unwrap());
        assert!(store.list_jobs().unwrap().is_empty());
    }
}
