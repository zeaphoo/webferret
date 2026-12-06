//! On-disk engine health, so a rest learned in one process holds in the next.
//!
//! One small JSON file per engine under `<data_dir>/engine-health/`, written by write-then-rename so a
//! reader never observes a half-written record. A file rather than a database: the ledger needs to
//! survive a process boundary and nothing more, and pulling the cache's schema into a module that
//! caches nothing would be a dependency bought for one table.
//!
//! A corrupt or unreadable record is a fresh record, logged at debug. An engine whose health cannot be
//! read is an engine with no known failures, which is the safe direction: it gets tried, and a real
//! failure re-records itself. Treating it as resting would let one corrupt file silence an engine
//! indefinitely. `docs/spec/ledger.md` is the written form.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::engine::FailureReason;

/// A rest never exceeds this: a failure streak is a reason to stop asking for a while, not a reason
/// to give up on an engine forever.
const MAX_REST_MS: u64 = 24 * 60 * 60 * 1000;
/// The exponent is capped so the multiplication cannot be asked for a value no number holds.
const MAX_SHIFT: u32 = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineRecord {
    #[serde(default)]
    pub engine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_success_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_failure_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub consecutive_failures: u32,
    /// Epoch ms before which the engine should not be called. `0` means not resting.
    #[serde(default)]
    pub resting_until: u64,
}

impl EngineRecord {
    pub fn is_resting(&self, now_ms: u64) -> bool {
        self.resting_until > now_ms
    }

    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        self.resting_until.saturating_sub(now_ms)
    }
}

#[derive(Debug, Clone)]
pub struct Ledger {
    dir: PathBuf,
    rest_base_ms: u64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis() as u64
}

impl Ledger {
    pub fn new(data_dir: impl AsRef<Path>, rest_base_ms: u64) -> Self {
        Self {
            dir: data_dir.as_ref().join("engine-health"),
            rest_base_ms,
        }
    }

    pub fn path_for(&self, engine: &str) -> PathBuf {
        // Engine names are ours (a closed set of `&'static str`), but a plugin
        // engine name is not, so the filename is sanitised rather than trusted.
        let safe: String = engine
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.dir.join(format!("{safe}.json"))
    }

    pub fn read(&self, engine: &str) -> EngineRecord {
        let path = self.path_for(engine);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return EngineRecord::default();
        };
        serde_json::from_str(&raw).unwrap_or_else(|err| {
            tracing::debug!(engine, error = %err, "ignoring unreadable engine ledger record");
            EngineRecord::default()
        })
    }

    pub fn write(&self, record: &EngineRecord) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.path_for(&record.engine);
        // Write-then-rename: a concurrent reader sees either the old record or the new one, never a
        // truncated one. The temporary name does not end in `.json`, which is what keeps it out of
        // `snapshot` even if a rename never happens.
        let temporary = path.with_extension(format!("json.tmp{}", std::process::id()));
        std::fs::write(&temporary, serde_json::to_vec_pretty(record)?)?;
        std::fs::rename(&temporary, &path)
    }

    /// Record a success: clear the rest and the failure streak.
    pub fn record_success(&self, engine: &str) {
        let mut rec = self.read(engine);
        rec.engine = engine.to_string();
        rec.last_success_at = Some(now_ms());
        rec.consecutive_failures = 0;
        rec.resting_until = 0;
        if let Err(e) = self.write(&rec) {
            tracing::debug!(engine, error = %e, "could not persist engine success");
        }
    }

    /// Record a failure and put the engine to rest.
    ///
    /// A challenge rests the engine like any other failure: a captcha that appears
    /// once tends to appear again within minutes, and retrying it wastes the whole
    /// pool budget. `retry_after` from the remote, when present, sets the rest
    /// directly — the remote knows better than our backoff curve.
    pub fn record_failure(
        &self,
        engine: &str,
        reason: FailureReason,
        retry_after_ms: Option<u64>,
    ) -> u64 {
        let now = now_ms();
        let mut rec = self.read(engine);
        rec.engine = engine.to_string();
        rec.last_failure_at = Some(now);
        rec.reason = Some(reason.as_str().to_string());
        rec.consecutive_failures = rec.consecutive_failures.saturating_add(1);

        let shift = rec.consecutive_failures.saturating_sub(1).min(MAX_SHIFT);
        let backoff = self
            .rest_base_ms
            .saturating_mul(1u64 << shift)
            .min(MAX_REST_MS);
        let rest = retry_after_ms
            .map(|r| r.min(MAX_REST_MS))
            .unwrap_or(backoff);

        rec.resting_until = now.saturating_add(rest);
        if let Err(e) = self.write(&rec) {
            tracing::debug!(engine, error = %e, "could not persist engine failure");
        }
        rest
    }

    /// Whether the engine may be dispatched now, and if not, for how much longer.
    pub fn rest_status(&self, engine: &str) -> Option<(FailureReason, u64)> {
        let rec = self.read(engine);
        let now = now_ms();
        if !rec.is_resting(now) {
            return None;
        }
        // A record whose reason is missing or unrecognised reports the generic failure: the engine is
        // still resting, and inventing `challenge` for it would be a claim about a cause nobody
        // recorded.
        let reason = rec
            .reason
            .as_deref()
            .and_then(FailureReason::from_wire)
            .unwrap_or(FailureReason::Error);
        Some((reason, rec.remaining_ms(now)))
    }

    /// Every record on disk, for diagnostics and for the snapshot tests.
    pub fn snapshot(&self) -> BTreeMap<String, EngineRecord> {
        let mut out = BTreeMap::new();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return out;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            if let Ok(rec) = serde_json::from_str::<EngineRecord>(&raw)
                && !rec.engine.is_empty()
            {
                out.insert(rec.engine.clone(), rec);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ferret-ledger-{tag}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_fresh_ledger_lets_an_engine_run() {
        let dir = tempdir("fresh");
        let ledger = Ledger::new(&dir, 30_000);
        assert!(ledger.rest_status("bing").is_none());
    }

    #[test]
    fn a_failure_rests_the_engine() {
        let dir = tempdir("rest");
        let ledger = Ledger::new(&dir, 30_000);
        let rest = ledger.record_failure("bing", FailureReason::Challenge, None);
        assert_eq!(rest, 30_000);

        let (reason, remaining) = ledger.rest_status("bing").expect("should be resting");
        assert_eq!(reason, FailureReason::Challenge);
        assert!(remaining > 0 && remaining <= 30_000);
    }

    #[test]
    fn backoff_escalates_then_caps() {
        let dir = tempdir("backoff");
        let ledger = Ledger::new(&dir, 1_000);
        assert_eq!(
            ledger.record_failure("e", FailureReason::Error, None),
            1_000
        );
        assert_eq!(
            ledger.record_failure("e", FailureReason::Error, None),
            2_000
        );
        assert_eq!(
            ledger.record_failure("e", FailureReason::Error, None),
            4_000
        );

        // Hammer it past the cap.
        for _ in 0..40 {
            ledger.record_failure("e", FailureReason::Error, None);
        }
        let rec = ledger.read("e");
        assert!(rec.resting_until > 0);
        let now = now_ms();
        assert!(
            rec.remaining_ms(now) <= MAX_REST_MS,
            "rest must be capped at a day"
        );
    }

    #[test]
    fn a_retry_after_wins_over_the_backoff_curve() {
        let dir = tempdir("retryafter");
        let ledger = Ledger::new(&dir, 30_000);
        let rest = ledger.record_failure("e", FailureReason::RateLimit, Some(5_000));
        assert_eq!(rest, 5_000, "the remote's own answer beats our curve");
    }

    #[test]
    fn a_success_clears_the_rest_and_the_streak() {
        let dir = tempdir("success");
        let ledger = Ledger::new(&dir, 30_000);
        ledger.record_failure("e", FailureReason::Error, None);
        ledger.record_failure("e", FailureReason::Error, None);
        ledger.record_success("e");

        assert!(ledger.rest_status("e").is_none());
        let rec = ledger.read("e");
        assert_eq!(rec.consecutive_failures, 0);
        assert_eq!(rec.resting_until, 0);
        assert!(rec.last_success_at.is_some());
    }

    /// A second ledger over the same directory must see the first one's rest —
    /// this is the property that makes a CLI run and an MCP run share state.
    #[test]
    fn state_survives_a_new_ledger_instance() {
        let dir = tempdir("cross");
        Ledger::new(&dir, 60_000).record_failure("ddg", FailureReason::Challenge, None);
        let second = Ledger::new(&dir, 60_000);
        assert!(second.rest_status("ddg").is_some());
    }

    #[test]
    fn a_corrupt_record_is_ignored_not_fatal() {
        let dir = tempdir("corrupt");
        let ledger = Ledger::new(&dir, 30_000);
        std::fs::create_dir_all(dir.join("engine-health")).unwrap();
        std::fs::write(dir.join("engine-health/bing.json"), b"{not json").unwrap();

        assert!(
            ledger.rest_status("bing").is_none(),
            "unreadable means no known rest"
        );
        // And a subsequent failure rewrites it cleanly.
        ledger.record_failure("bing", FailureReason::Timeout, None);
        assert!(ledger.rest_status("bing").is_some());
    }

    #[test]
    fn an_unrecognised_reason_is_a_generic_failure_not_an_invented_one() {
        let dir = tempdir("reason");
        let ledger = Ledger::new(&dir, 30_000);
        std::fs::create_dir_all(dir.join("engine-health")).unwrap();
        std::fs::write(
            dir.join("engine-health/e.json"),
            format!(
                r#"{{"engine":"e","reason":"teapot","resting_until":{}}}"#,
                now_ms() + 60_000
            ),
        )
        .unwrap();
        let (reason, _) = ledger.rest_status("e").expect("still resting");
        assert_eq!(reason, FailureReason::Error);
    }

    #[test]
    fn the_snapshot_skips_a_temporary_file() {
        let dir = tempdir("snapshot");
        let ledger = Ledger::new(&dir, 1_000);
        ledger.record_failure("e", FailureReason::Timeout, None);
        // A half-written record that was never renamed must not appear as an engine.
        std::fs::write(
            dir.join("engine-health").join("half.json.tmp999"),
            br#"{"engine":"half"}"#,
        )
        .unwrap();
        let snapshot = ledger.snapshot();
        assert!(snapshot.contains_key("e"));
        assert!(
            !snapshot.contains_key("half"),
            "a temporary file is not a record"
        );
    }

    #[test]
    fn the_reason_strings_round_trip_through_the_wire_names() {
        for reason in [
            FailureReason::Challenge,
            FailureReason::RateLimit,
            FailureReason::Timeout,
            FailureReason::Error,
        ] {
            assert_eq!(FailureReason::from_wire(reason.as_str()), Some(reason));
        }
        assert_eq!(FailureReason::from_wire("teapot"), None);
    }

    #[test]
    fn an_engine_name_cannot_escape_the_directory() {
        let dir = tempdir("path");
        let ledger = Ledger::new(&dir, 1_000);
        let path = ledger.path_for("../../etc/passwd");
        assert_eq!(path.parent(), Some(dir.join("engine-health").as_path()));
    }
}
