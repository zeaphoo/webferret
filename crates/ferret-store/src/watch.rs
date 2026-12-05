//! Watched URLs: the `watch_jobs` table.
//!
//! Transcribed from the reference's `watch/store.ts`. Two details decide whether the two
//! implementations can share a directory:
//!
//! * **The id is a fingerprint** of `url`, `interval_seconds` and `selector`, separated by a
//!   **NUL byte** — `${url}\0${interval}\0${selector ?? ''}`. The separator is invisible in a
//!   terminal, which is how it was found: a space-separated hash produced a different id for
//!   every job, and a shared table would have quietly held two of everything.
//! * **`staleness_seconds` is computed on read**, from `last_check_at` (or `created_at` when the
//!   job has never run). Storing it would freeze a number that is a function of "now".

use rusqlite::{OptionalExtension, params};

use crate::{Store, StoreError};

/// Where a job stands. `Errored` exists in the reference's type and no code path sets it; it is
/// kept so a directory written by either implementation round-trips.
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
    /// Milliseconds since the epoch, UTC — the reference's own unit, so a shared row reads the
    /// same in both.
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
/// sha256 over `url \0 interval \0 selector`: NUL bytes, not spaces, and hashed rather than used
/// raw. Both halves were found by running the other implementation against the same table — a
/// space-separated, unhashed key produced a *different, longer* id that the reference could not
/// read back, so a shared directory would have held two rows for one watched URL.
pub fn fingerprint(url: &str, interval_seconds: i64, selector: Option<&str>) -> String {
    crate::content::sha256_hex(&format!(
        "{url}\0{interval_seconds}\0{}",
        selector.unwrap_or("")
    ))
}

const COLUMNS: &str = "id, url, interval_seconds, selector, last_check_at, last_content_hash, status, notification, created_at";

fn map_row(row: &rusqlite::Row<'_>, now_ms: i64) -> rusqlite::Result<WatchJob> {
    let interval_seconds: i64 = row.get(2)?;
    let created_at: i64 = row.get(8)?;
    let last_check_at: Option<i64> = row.get(4)?;
    let reference = last_check_at.unwrap_or(created_at);
    let due_at = reference + interval_seconds * 1000;
    Ok(WatchJob {
        id: row.get(0)?,
        url: row.get(1)?,
        interval_seconds,
        selector: row.get(3)?,
        last_check_at,
        last_content_hash: row.get(5)?,
        status: JobStatus::parse(&row.get::<_, String>(6)?).unwrap_or(JobStatus::Active),
        notification: row.get(7)?,
        created_at,
        // Floored, as the reference does: a stale job's number must not look like a countdown.
        staleness_seconds: (now_ms - due_at).div_euclid(1000),
    })
}

/// Milliseconds now, from the same clock the store's timestamps come from.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl Store {
    /// Create a job, or return the one this triple already identifies.
    ///
    /// Idempotency is by fingerprint rather than by "url already watched": changing the interval
    /// is a different job, and the reference lets it be two.
    pub fn create_job(&self, job: &NewJob) -> Result<WatchJob, StoreError> {
        let id = fingerprint(&job.url, job.interval_seconds, job.selector.as_deref());
        if let Some(existing) = self.get_job(&id)? {
            return Ok(existing);
        }
        let now = now_ms();
        self.conn().execute(
            "INSERT INTO watch_jobs (id, url, interval_seconds, selector, last_check_at, last_content_hash, status, notification, created_at) VALUES (?1,?2,?3,?4,NULL,NULL,'active',?5,?6)",
            params![
                id,
                job.url,
                job.interval_seconds,
                job.selector,
                job.notification,
                now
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
        let now = now_ms();
        let rows = stmt.query_map([], |row| map_row(row, now))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_job(&self, id: &str) -> Result<Option<WatchJob>, StoreError> {
        let conn = self.conn();
        let now = now_ms();
        conn.query_row(
            &format!("SELECT {COLUMNS} FROM watch_jobs WHERE id = ?1"),
            params![id],
            |row| map_row(row, now),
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
    /// A job that has never run is due once its **creation** has aged past the interval, so a
    /// freshly created job does not fire on the next tool call.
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
        let rows = stmt.query_map(params![now], |row| map_row(row, now))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

/// The clock a check stamps its row with.
pub fn clock_ms() -> i64 {
    now_ms()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::in_memory().unwrap()
    }

    fn job(url: &str) -> NewJob {
        NewJob {
            url: url.to_string(),
            interval_seconds: 120,
            selector: None,
            notification: "inline".to_string(),
        }
    }

    #[test]
    fn the_fingerprint_is_the_reference_s_exactly() {
        // The id below is from the reference's own output (`w01-create`): sha256 over the triple,
        // NUL-separated. A space, or the raw string, gives a different id and one table would hold
        // two rows for one watched URL.
        assert_eq!(
            fingerprint("https://example.com/watch-me", 120, None),
            "9fce2747f47064f13010858f83eaa85cc256236df280e9632e9042d3c7b06c83"
        );
        assert_eq!(
            fingerprint("https://example.com/watch-check", 120, None),
            "692636ed7eb4a310a60a7f2e9a66b1a3d841adc74b1a67c7c389decfa4423973"
        );
        assert_ne!(
            fingerprint("https://example.com/a", 120, None),
            fingerprint("https://example.com/a", 120, Some("h1"))
        );
        assert_ne!(
            fingerprint("https://example.com/a", 120, None),
            fingerprint("https://example.com/a", 121, None)
        );
    }

    #[test]
    fn creating_the_same_job_twice_returns_the_first() {
        let s = store();
        let first = s.create_job(&job("https://example.com/a")).unwrap();
        let second = s.create_job(&job("https://example.com/a")).unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(first.created_at, second.created_at);
        assert_eq!(s.list_jobs().unwrap().len(), 1);
    }

    #[test]
    fn a_different_interval_is_a_different_job() {
        let s = store();
        let mut other = job("https://example.com/a");
        other.interval_seconds = 600;
        s.create_job(&job("https://example.com/a")).unwrap();
        s.create_job(&other).unwrap();
        assert_eq!(s.list_jobs().unwrap().len(), 2);
    }

    #[test]
    fn a_new_job_is_not_overdue_until_its_interval_has_passed() {
        let s = store();
        let created = s.create_job(&job("https://example.com/a")).unwrap();
        assert!(s.overdue_jobs(created.created_at).unwrap().is_empty());
        let later = created.created_at + 121_000;
        assert_eq!(s.overdue_jobs(later).unwrap().len(), 1);
    }

    #[test]
    fn a_paused_job_never_fires() {
        let s = store();
        let created = s.create_job(&job("https://example.com/a")).unwrap();
        s.set_job_status(&created.id, JobStatus::Paused).unwrap();
        assert!(
            s.overdue_jobs(created.created_at + 10_000_000)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn staleness_is_a_function_of_now_not_of_the_row() {
        let s = store();
        let created = s.create_job(&job("https://example.com/a")).unwrap();
        // A job created just now is due one interval from now: not stale.
        assert!(
            created.staleness_seconds <= 0,
            "a fresh job is not overdue: {}",
            created.staleness_seconds
        );

        // Checked ten minutes ago, with a two-minute interval: eight minutes overdue.
        s.record_check(&created.id, now_ms() - 600_000, "abc")
            .unwrap();
        let read = s.get_job(&created.id).unwrap().unwrap();
        assert_eq!(read.last_content_hash.as_deref(), Some("abc"));
        assert!(
            (470..=490).contains(&read.staleness_seconds),
            "ten minutes after a check with a two-minute interval is eight minutes overdue,              not {}",
            read.staleness_seconds
        );
    }

    #[test]
    fn a_check_stamps_the_row_and_a_missing_job_reports_none() {
        let s = store();
        let created = s.create_job(&job("https://example.com/a")).unwrap();
        let stamped = s.record_check(&created.id, 1_000, "hash").unwrap();
        assert_eq!(stamped.unwrap().last_check_at, Some(1_000));
        assert!(s.record_check("nope", 1, "h").unwrap().is_none());
        assert!(
            s.set_job_status("nope", JobStatus::Paused)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn deleting_reports_whether_anything_went() {
        let s = store();
        let created = s.create_job(&job("https://example.com/a")).unwrap();
        assert!(s.delete_job(&created.id).unwrap());
        assert!(!s.delete_job(&created.id).unwrap());
        assert!(s.list_jobs().unwrap().is_empty());
    }

    #[test]
    fn listing_is_oldest_first() {
        let s = store();
        s.create_job(&job("https://example.com/one")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.create_job(&job("https://example.com/two")).unwrap();
        let jobs = s.list_jobs().unwrap();
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].url, "https://example.com/one");
    }
}
