//! Small helpers for engines whose payload is JSON.
//!
//! Every one of them is total: a field of the wrong type reads as absent rather than
//! panicking, because an upstream shape change must degrade to one engine's failure and
//! never to a crashed search. The reference has the same `asString`/`asNumber` pair for
//! the same reason.

use serde_json::Value;

/// A non-empty string, or nothing.
pub fn as_str(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.is_empty())
}

/// A finite number, or nothing.
pub fn as_f64(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite())
}

pub fn as_u64(value: &Value) -> Option<u64> {
    value.as_u64()
}

/// First non-empty string at `path`.
pub fn text_at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut node = value;
    for key in path {
        node = node.get(*key)?;
    }
    as_str(node)
}

/// `YYYY-MM-DDT00:00:00.000Z` from a four-digit year, which is the shape the reference
/// emits for a paper whose only date is its year.
pub fn year_to_iso(year: u64) -> String {
    format!("{year:04}-01-01T00:00:00.000Z")
}

/// Seconds since the epoch as an ISO-8601 instant.
pub fn epoch_seconds_to_iso(seconds: i64) -> Option<String> {
    let days = seconds.div_euclid(86_400);
    let secs_of_day = seconds.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (h, min, s) = (
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60,
    );
    Some(format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}.000Z"))
}

/// ISO-8601 date or timestamp to seconds since the epoch, for engines that filter by
/// epoch (`created_at_i>…`).
pub fn iso_to_epoch_seconds(raw: &str) -> Option<i64> {
    let date = raw.split('T').next()?;
    let mut parts = date.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    Some(days_from_civil(y, m, d) * 86_400)
}

pub fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    text.chars().take(limit).collect()
}

/// Strip tags and collapse whitespace, for engines that return HTML fragments in a JSON
/// field.
pub fn strip_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_missing_or_empty_field_is_none() {
        assert_eq!(as_str(&json!(null)), None);
        assert_eq!(as_str(&json!("")), None);
        assert_eq!(as_str(&json!("x")), Some("x"));
        assert_eq!(as_f64(&json!("x")), None);
        assert_eq!(text_at(&json!({"a": {"b": "c"}}), &["a", "b"]), Some("c"));
        assert_eq!(text_at(&json!({"a": null}), &["a", "b"]), None);
    }

    #[test]
    fn a_year_becomes_a_timestamp() {
        assert_eq!(year_to_iso(2024), "2024-01-01T00:00:00.000Z");
    }

    #[test]
    fn epochs_round_trip() {
        let iso = epoch_seconds_to_iso(1_767_225_906).unwrap();
        assert_eq!(iso, "2026-01-01T00:05:06.000Z");
        // Round trip is at day resolution: the filter form is a date, not an instant.
        assert_eq!(iso_to_epoch_seconds(&iso), Some(1_767_225_600));
        assert_eq!(iso_to_epoch_seconds("2026-01-01"), Some(1_767_225_600));
    }

    #[test]
    fn html_fragments_lose_their_tags() {
        assert_eq!(strip_html("<p>a  <b>bold</b>\n claim</p>"), "a bold claim");
        assert_eq!(strip_html("plain"), "plain");
    }

    #[test]
    fn truncation_counts_characters_not_bytes() {
        assert_eq!(truncate("日本語のテキスト", 3), "日本語");
        assert_eq!(truncate("short", 10), "short");
    }
}
