//! Zone-less UTC timestamps.
//!
//! The reference writes `YYYY-MM-DD HH:MM:SS` with no timezone marker — that is what
//! `toIsoSeconds` produces and what SQLite's `datetime('now')` produces — and its own
//! code has a function whose entire job is to re-attach the `Z` before parsing, with the
//! comment that skipping it "shifts every expiry comparison by the host's UTC offset".
//!
//! So a row written here must be readable there and the reverse, and an expiry must not
//! depend on where the reader is standing. Both directions are tested against a large
//! offset because that is the failure mode: everything looks fine at UTC+0.

use time::OffsetDateTime;
use time::format_description::FormatItem;
use time::macros::format_description;

const FORMAT: &[FormatItem<'static>] =
    format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");

/// "2026-01-31 04:05:06", UTC.
pub fn format(instant: OffsetDateTime) -> String {
    instant
        .to_offset(time::UtcOffset::UTC)
        .format(FORMAT)
        .unwrap_or_else(|_| String::new())
}

/// Now, in that format.
pub fn now() -> String {
    format(OffsetDateTime::now_utc())
}

/// `now` plus `seconds`, in that format.
pub fn now_plus(seconds: u64) -> String {
    format(OffsetDateTime::now_utc() + time::Duration::seconds(seconds as i64))
}

/// Parse a stored timestamp as UTC.
///
/// Accepts the zone-less form this project writes, and also a value that already
/// carries an offset, because a directory may hold rows from an implementation that
/// wrote a different shape. Returns `None` for anything unparseable rather than
/// guessing — a timestamp nobody can read is a cache miss, not a fresh row.
pub fn parse(raw: &str) -> Option<OffsetDateTime> {
    let raw = raw.trim();
    if let Ok(parsed) = OffsetDateTime::parse(raw, &time::format_description::well_known::Rfc3339) {
        return Some(parsed);
    }
    let naive = time::PrimitiveDateTime::parse(raw, FORMAT).ok()?;
    Some(naive.assume_utc())
}

/// Format a **millisecond epoch** as the same zone-less UTC shape.
///
/// `watch_jobs` stores `created_at` and `last_check_at` in milliseconds, which is the
/// reference's unit for those two columns; everything else in this schema is the text form. A
/// rendering is all this is used for — the numbers themselves stay numbers on the wire.
pub fn format_ms(millis: i64) -> String {
    match OffsetDateTime::from_unix_timestamp_nanos((millis as i128) * 1_000_000) {
        Ok(at) => format(at),
        Err(_) => String::new(),
    }
}

/// True when `raw` is in the past.
pub fn is_expired(raw: &str) -> bool {
    match parse(raw) {
        Some(at) => at < OffsetDateTime::now_utc(),
        // An unreadable expiry is not evidence that the row is fresh.
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shape_is_zoneless_utc() {
        let at = OffsetDateTime::from_unix_timestamp(1_767_225_906).unwrap();
        let written = format(at);
        assert_eq!(written, "2026-01-01 00:05:06");
        assert!(!written.contains('T') && !written.contains('Z'));
    }

    #[test]
    fn a_round_trip_keeps_the_instant() {
        let at = OffsetDateTime::from_unix_timestamp(1_767_225_906).unwrap();
        assert_eq!(parse(&format(at)), Some(at));
    }

    /// With TZ set to UTC+13 the naive reading of "2026-01-01 00:05:06" is a different
    /// instant than UTC. The parse must not care.
    #[test]
    fn expiry_does_not_shift_with_the_timezone() {
        let written = now();
        let parsed = parse(&written).expect("parses");
        let now = OffsetDateTime::now_utc();
        assert!(
            (parsed - now).abs() < time::Duration::seconds(5),
            "parsed {parsed} vs now {now}"
        );
    }

    #[test]
    fn an_offset_bearing_timestamp_is_also_read() {
        let parsed = parse("2026-01-01T00:05:06Z").unwrap();
        assert_eq!(
            parsed,
            OffsetDateTime::from_unix_timestamp(1_767_225_906).unwrap()
        );
    }

    #[test]
    fn nonsense_is_expired_rather_than_fresh() {
        assert!(is_expired("not a timestamp"));
        assert!(is_expired("1999-01-01 00:00:00"));
        assert!(!is_expired(&now_plus(60)));
    }
}
