//! Query intent: which engine pool answers this query.
//!
//! Ported from the reference's `intent-router.ts`, including its order and its two
//! error-token predicates. The order is the algorithm: `papers` beats everything, a hard
//! `code` signal beats a docs phrase, and an error-shaped token does **not** route to
//! `code` — it only suppresses `docs`. That last one is the difference between a
//! debugging query reaching issue trackers and it reaching an API reference.
//!
//! The previous version of this file was written to be conservative on purpose ("the bar
//! for leaving `general` is a strong signal"). That is a defensible engineering position
//! and the wrong one for a port: the reference's thresholds are what decide which pool
//! answers, so every deviation is a whole engine set. Two of the parity disagreements
//! (`t01`, `m01`) were exactly that.

use ferret_core::Vertical;

use crate::patterns::Regex;

/// Words that mean the caller wants literature.
const PAPERS_RE: &str =
    r"\b(arxiv|paper|cite|citation|doi|preprint|whitepaper|journal|pubmed|proceedings)\b";

/// Signals that are code and nothing else.
const CODE_HARD_RE: &str = r"\b(github|pull request|pr #|commit|stack overflow|stackoverflow|compile error|typeerror|traceback|exception)\b";

/// A language name. Not enough on its own — it needs a how-to verb beside it.
const LANG_TOKEN_RE: &str =
    r"\b(python|typescript|javascript|rust|go|c\+\+|npm|cargo|pip|regex|sql|bash)\b";

/// The verb half of the same rule.
const HOWTO_VERB_RE: &str = r"\b(error|fix|debug|compile)\b";

/// A phrasing that asks for reference material.
const DOCS_PHRASE_RE: &str =
    r"(how to|tutorial|reference|api|documentation|docs for|mdn|devdocs|guide|getting started)";

/// Topical words that mean "the web right now".
///
/// Bare years were in this pattern once and were removed from the reference for a good
/// reason: `vector database choice 2026` routed to a news feed and came back with a
/// logistics company. A year is only a date; a word has to say "recent".
const NEWS_RE: &str =
    r"\b(latest|today|yesterday|this week|news|breaking|recent|update|announcement)\b";

/// The broad token family: anything worth quoting as one atom.
const QUOTE_TOKEN_RE: &str =
    r"\b[A-Z][A-Z0-9_]{4,}\b|\b[A-Z][a-z]+(?:[A-Z][a-z]+)*(?:Error|Exception|Warning)\b";

const ERRNO_RE: &str = r"\bE[A-Z]{3,}\b";
const UNDERSCORE_CODE_RE: &str = r"\b[A-Z][A-Z0-9]*_[A-Z0-9_]+\b";
const CODE_WITH_NUMBER_RE: &str = r"\b[A-Z]{3,}\s+\d{2,}\b";
const ERROR_CLASS_RE: &str = r"\b[A-Z][a-z]+(?:[A-Z][a-z]+)*(?:Error|Exception|Warning)\b";

const MIN_YEAR: i64 = 1990;
const MAX_YEAR: i64 = 2099;
const MS_PER_DAY: i64 = 86_400_000;

/// A date range the query asked for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DateHint {
    pub from_date: Option<String>,
    pub to_date: Option<String>,
}

impl DateHint {
    fn from(from_date: impl Into<String>) -> Self {
        Self {
            from_date: Some(from_date.into()),
            to_date: None,
        }
    }

    fn range(from_date: impl Into<String>, to_date: impl Into<String>) -> Self {
        Self {
            from_date: Some(from_date.into()),
            to_date: Some(to_date.into()),
        }
    }
}

/// True only for genuinely error-shaped tokens.
///
/// Deliberately not "any ALL-CAPS word". The reference documents the incident: a broad
/// rule caught `HTTPS` and `README`, and a query about HTTPS certificates was routed to a
/// debugging pool. This predicate drives routing, so it is the strict one.
pub fn query_has_error_token(query: &str) -> bool {
    if query.is_empty() {
        return false;
    }
    Regex::sensitive(ERRNO_RE).search(query).is_some()
        || Regex::sensitive(UNDERSCORE_CODE_RE).search(query).is_some()
        || Regex::sensitive(CODE_WITH_NUMBER_RE)
            .search(query)
            .is_some()
        || Regex::sensitive(ERROR_CLASS_RE).search(query).is_some()
}

/// Every quotable code token, in order.
///
/// Broad on purpose: quoting an ordinary acronym as one atom is harmless, and this
/// family never changes routing.
pub fn extract_error_tokens(query: &str) -> Vec<String> {
    if query.is_empty() {
        return Vec::new();
    }
    Regex::sensitive(QUOTE_TOKEN_RE)
        .captures_all(query)
        .into_iter()
        .collect()
}

/// Classify a query, with a caller override and an injectable clock.
pub fn classify_at(
    query: &str,
    hint: Option<Vertical>,
    now: Offset,
) -> (Vertical, Option<DateHint>) {
    let date_hint = parse_date_hint(query, now);
    if let Some(hint) = hint {
        return (hint, date_hint);
    }
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return (Vertical::General, None);
    }

    // An error token makes this a debugging lookup rather than a documentation request,
    // even when it also contains a docs phrase. It suppresses the docs branch; it does
    // not promote code.
    let has_error_token = query_has_error_token(trimmed);

    // The reference states two separate code rules — a hard signal, and a language name
    // beside a how-to verb — and both land on `code`. Written as two rules rather than
    // one alternation because they are genuinely different: the hard signal is enough on
    // its own, the language is not.
    let code_signal =
        matches_code_hard(trimmed) || (matches_language(trimmed) && matches_howto_verb(trimmed));

    let vertical = if matches_papers(trimmed) {
        Vertical::Papers
    } else if code_signal {
        Vertical::Code
    } else if !has_error_token && (matches_docs_phrase(trimmed) || contains_ci(trimmed, "learn")) {
        Vertical::Docs
    } else if matches_news(trimmed) || date_hint.is_some() {
        Vertical::News
    } else {
        Vertical::General
    };

    (vertical, date_hint)
}

/// Classify with the real clock and no date-bound override.
pub fn resolve(
    query: &str,
    _has_date_bound: bool,
    override_vertical: Option<Vertical>,
) -> Vertical {
    classify_at(query, override_vertical, Offset::now()).0
}

fn matches_papers(q: &str) -> bool {
    Regex::new(PAPERS_RE).search(q).is_some()
}
fn matches_code_hard(q: &str) -> bool {
    Regex::new(CODE_HARD_RE).search(q).is_some()
}
fn matches_language(q: &str) -> bool {
    Regex::new(LANG_TOKEN_RE).search(q).is_some()
}
fn matches_howto_verb(q: &str) -> bool {
    Regex::new(HOWTO_VERB_RE).search(q).is_some()
}
fn matches_docs_phrase(q: &str) -> bool {
    Regex::new(DOCS_PHRASE_RE).search(q).is_some()
}
fn matches_news(q: &str) -> bool {
    Regex::new(NEWS_RE).search(q).is_some()
}
fn contains_ci(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(needle)
}

/// A clock, in milliseconds since the epoch.
///
/// Passed in rather than read from the environment so "last 3 days" is testable. The
/// reference calls this `opts.now` for the same reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offset(pub i64);

impl Offset {
    pub fn now() -> Self {
        Self(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0),
        )
    }

    pub fn from_ymd(year: i64, month: i64, day: i64) -> Self {
        // Days since the epoch, by the civil-from-days algorithm inverted. Kept small
        // rather than pulling a calendar crate in for a clock.
        let y = year - if month <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let mp = (month + 9) % 12;
        let doy = (153 * mp + 2) / 5 + day - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        Self(days * MS_PER_DAY)
    }

    fn plus_days(self, days: i64) -> Self {
        Self(self.0 + days * MS_PER_DAY)
    }

    /// `YYYY-MM-DD`, UTC.
    fn ymd(self) -> String {
        let days = self.0.div_euclid(MS_PER_DAY);
        let (y, m, d) = civil_from_days(days);
        format!("{y:04}-{m:02}-{d:02}")
    }

    fn year(self) -> i64 {
        civil_from_days(self.0.div_euclid(MS_PER_DAY)).0
    }

    fn minus_days(self, days: i64) -> String {
        self.plus_days(-days).ymd()
    }
}

/// Howard Hinnant's `civil_from_days`, the inverse of the algorithm above.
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

fn valid_year(y: i64) -> bool {
    (MIN_YEAR..=MAX_YEAR).contains(&y)
}

/// The fifteen date forms the reference recognises, in its order.
///
/// The order matters: `between 2020 and 2023` must be read before `in 2020` gets a
/// chance to match the second year and produce a one-sided bound.
pub fn parse_date_hint(query: &str, now: Offset) -> Option<DateHint> {
    if query.is_empty() {
        return None;
    }
    let q = query;

    if let Some((y1, y2)) = two_years(q, r"\bbetween\s+(\d{4})\s+and\s+(\d{4})\b") {
        if valid_year(y1) && valid_year(y2) && y1 <= y2 {
            return Some(DateHint::range(
                format!("{y1:04}-01-01"),
                format!("{y2:04}-12-31"),
            ));
        }
        return None;
    }
    if let Some((y1, y2)) = two_years(q, r"\bfrom\s+(\d{4})\s+to\s+(\d{4})\b") {
        if valid_year(y1) && valid_year(y2) && y1 <= y2 {
            return Some(DateHint::range(
                format!("{y1:04}-01-01"),
                format!("{y2:04}-12-31"),
            ));
        }
        return None;
    }
    if let Some(y) = one_year(q, r"\bsince\s+(\d{4})\b") {
        return valid_year(y).then(|| DateHint::from(format!("{y:04}-01-01")));
    }
    if let Some(y) = one_year(q, r"\b(?:in|after|starting)\s+(\d{4})\b") {
        return valid_year(y).then(|| DateHint::from(format!("{y:04}-01-01")));
    }
    if let Some(y) = one_year(q, r"\bbefore\s+(\d{4})\b") {
        return valid_year(y).then(|| DateHint {
            from_date: None,
            to_date: Some(format!("{:04}-12-31", y - 1)),
        });
    }
    for pattern in [
        r"\blast\s+(\d+)\s+(days?|weeks?|months?|years?)\b",
        r"\bpast\s+(\d+)\s+(days?|weeks?|months?|years?)\b",
    ] {
        if let Some(hint) = with_unit(q, pattern, now) {
            return Some(hint);
        }
    }
    if Regex::new(r"\btoday\b").is_match_ci(q) {
        let d = now.ymd();
        return Some(DateHint::range(d.clone(), d));
    }
    if Regex::new(r"\byesterday\b").is_match_ci(q) {
        let d = now.minus_days(1);
        return Some(DateHint::range(d.clone(), d));
    }
    if Regex::new(r"\bthis\s+week\b").is_match_ci(q) {
        return Some(DateHint::from(now.minus_days(7)));
    }
    if Regex::new(r"\bthis\s+month\b").is_match_ci(q) {
        return Some(DateHint::from(now.minus_days(30)));
    }
    if Regex::new(r"\bthis\s+year\b").is_match_ci(q) {
        return Some(DateHint::from(format!("{:04}-01-01", now.year())));
    }
    None
}

fn two_years(q: &str, pattern: &str) -> Option<(i64, i64)> {
    let caps = Regex::new(pattern).capture(q)?;
    Some((caps.get(1)?.parse().ok()?, caps.get(2)?.parse().ok()?))
}

fn one_year(q: &str, pattern: &str) -> Option<i64> {
    Regex::new(pattern).capture(q)?.get(1)?.parse().ok()
}

fn with_unit(q: &str, pattern: &str, now: Offset) -> Option<DateHint> {
    let caps = Regex::new(pattern).capture(q)?;
    let n: i64 = caps.get(1)?.parse().ok()?;
    if n <= 0 {
        return None;
    }
    let unit = caps.get(2)?.to_lowercase();
    let days = if unit.starts_with("day") {
        n
    } else if unit.starts_with("week") {
        7 * n
    } else if unit.starts_with("month") {
        30 * n
    } else if unit.starts_with("year") {
        365 * n
    } else {
        return None;
    };
    Some(DateHint::from(now.minus_days(days)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Offset {
        Offset::from_ymd(2026, 6, 15)
    }

    fn vertical(q: &str) -> Vertical {
        classify_at(q, None, now()).0
    }

    #[test]
    fn ordinary_queries_stay_general() {
        for q in [
            "rust async runtime",
            "postgres logical replication",
            "kubernetes pod eviction",
            "how does TLS 1.3 handshake work",
            "https certificate renewal",
            "sqlite wal mode",
        ] {
            assert_eq!(vertical(q), Vertical::General, "{q}");
        }
    }

    #[test]
    fn a_paper_signal_wins_over_everything() {
        assert_eq!(vertical("arxiv transformer attention"), Vertical::Papers);
        assert_eq!(vertical("doi 10.1000 preprint"), Vertical::Papers);
        // ...even when a code signal is also present: the reference's order is the rule.
        assert_eq!(vertical("github paper citation doi"), Vertical::Papers);
    }

    #[test]
    fn a_hard_code_signal_is_code() {
        assert_eq!(vertical("github actions cache"), Vertical::Code);
        assert_eq!(vertical("stack overflow rust lifetime"), Vertical::Code);
        assert_eq!(vertical("traceback in django"), Vertical::Code);
    }

    /// The rule is a pair. A language alone says nothing about the intent.
    #[test]
    fn a_language_token_alone_is_not_code() {
        assert_eq!(vertical("rust"), Vertical::General);
        assert_eq!(vertical("rust release notes"), Vertical::General);
        assert_eq!(vertical("rust error handling"), Vertical::Code);
        assert_eq!(vertical("python debug segfault"), Vertical::Code);
    }

    #[test]
    fn a_docs_phrase_routes_to_docs() {
        assert_eq!(vertical("tokio tutorial"), Vertical::Docs);
        assert_eq!(vertical("stripe api reference"), Vertical::Docs);
        assert_eq!(vertical("getting started with sqlx"), Vertical::Docs);
    }

    /// The bug the reference documents: an error token must not be sent to a manual.
    #[test]
    fn an_error_token_suppresses_docs_rather_than_promoting_code() {
        assert_eq!(vertical("ENOENT api reference"), Vertical::General);
        assert_eq!(vertical("SQLSTATE 23505 duplicate key"), Vertical::General);
        // `TypeError` is also a hard code signal, and the reference's order puts code
        // before docs — so this one is `code`, not `general`. Kept as a test because it
        // is the case where the two rules overlap and the order decides.
        assert_eq!(vertical("TypeError guide"), Vertical::Code);
    }

    #[test]
    fn news_words_and_dates_route_to_news() {
        assert_eq!(vertical("latest rust release notes"), Vertical::News);
        assert_eq!(vertical("breaking changes this week"), Vertical::News);
        // `in YYYY` is one of the reference's fifteen date forms, so this IS news —
        // unlike a bare year token, which the reference removed from the news pattern
        // precisely because `vector database choice 2026` was routing to a news feed.
        assert_eq!(vertical("rust in 2024"), Vertical::News);
        assert_eq!(vertical("vector database choice 2026"), Vertical::General);
        // A bare year is not a news word: the reference removed bare years from the news
        // pattern after `vector database choice 2026` came back from a news feed.
        assert_eq!(vertical("rust release notes 2024"), Vertical::General);
    }

    #[test]
    fn the_caller_decides() {
        let (v, _) = classify_at("arxiv paper", Some(Vertical::Code), now());
        assert_eq!(v, Vertical::Code);
    }

    #[test]
    fn an_empty_query_is_general_and_says_nothing_about_dates() {
        assert_eq!(classify_at("", None, now()).0, Vertical::General);
        assert_eq!(classify_at("   ", None, now()).1, None);
    }

    #[test]
    fn ordinary_acronyms_are_not_errors() {
        for word in [
            "HTTPS", "README", "NGINX", "GRAPHQL", "OAUTH2", "SQLITE", "ASCII", "COVID", "SOLID",
        ] {
            assert!(
                !query_has_error_token(word),
                "{word} must not be strict-true: it would misroute a normal query"
            );
        }
    }

    #[test]
    fn genuinely_error_shaped_tokens_are_errors() {
        for word in [
            "EACCES",
            "ENOENT",
            "ERR_PNPM_OUTDATED_LOCKFILE",
            "HTTP_500",
            "SQLSTATE 23505",
            "HTTP 404",
            "TypeError",
            "NullPointerException",
        ] {
            assert!(
                query_has_error_token(word),
                "{word} should be an error token"
            );
        }
    }

    #[test]
    fn the_broad_family_finds_quotable_tokens() {
        assert_eq!(
            extract_error_tokens("fix ERR_MODULE_NOT_FOUND in node"),
            vec!["ERR_MODULE_NOT_FOUND"]
        );
        // Broad includes the benign ones on purpose: quoting them is harmless.
        assert_eq!(extract_error_tokens("HTTPS setup"), vec!["HTTPS"]);
    }

    #[test]
    fn a_year_range_is_inclusive() {
        assert_eq!(
            parse_date_hint("papers between 2020 and 2023", now()).unwrap(),
            DateHint::range("2020-01-01", "2023-12-31")
        );
        assert_eq!(
            parse_date_hint("work from 2019 to 2021", now()).unwrap(),
            DateHint::range("2019-01-01", "2021-12-31")
        );
    }

    #[test]
    fn a_reversed_range_is_not_a_range() {
        assert_eq!(parse_date_hint("between 2023 and 2020", now()), None);
        assert_eq!(parse_date_hint("from 2023 to 2019", now()), None);
    }

    #[test]
    fn a_single_sided_year_bound() {
        assert_eq!(
            parse_date_hint("since 2021", now()).unwrap(),
            DateHint::from("2021-01-01")
        );
        assert_eq!(
            parse_date_hint("before 2021", now()).unwrap(),
            DateHint {
                from_date: None,
                to_date: Some("2020-12-31".to_string())
            }
        );
        assert_eq!(parse_date_hint("since 1800", now()), None);
    }

    #[test]
    fn relative_dates_use_the_injected_clock() {
        assert_eq!(
            parse_date_hint("last 3 days", now()).unwrap(),
            DateHint::from("2026-06-12")
        );
        assert_eq!(
            parse_date_hint("past 2 weeks", now()).unwrap(),
            DateHint::from("2026-06-01")
        );
        assert_eq!(
            parse_date_hint("last 1 months", now()).unwrap(),
            DateHint::from("2026-05-16")
        );
        assert_eq!(
            parse_date_hint("last 1 years", now()).unwrap(),
            DateHint::from("2025-06-15")
        );
    }

    #[test]
    fn today_and_yesterday_are_single_days() {
        assert_eq!(
            parse_date_hint("news today", now()).unwrap(),
            DateHint::range("2026-06-15", "2026-06-15")
        );
        assert_eq!(
            parse_date_hint("news yesterday", now()).unwrap(),
            DateHint::range("2026-06-14", "2026-06-14")
        );
        assert_eq!(
            parse_date_hint("this week", now()).unwrap(),
            DateHint::from("2026-06-08")
        );
        assert_eq!(
            parse_date_hint("this year", now()).unwrap(),
            DateHint::from("2026-01-01")
        );
    }

    #[test]
    fn a_date_in_the_query_routes_to_news() {
        let (v, hint) = classify_at("rust releases last 3 days", None, now());
        assert_eq!(v, Vertical::News);
        assert!(hint.is_some());
    }

    #[test]
    fn the_civil_calendar_round_trips() {
        for (y, m, d) in [(1970, 1, 1), (2026, 6, 15), (1999, 12, 31), (2099, 2, 28)] {
            assert_eq!(
                Offset::from_ymd(y, m, d).ymd(),
                format!("{y:04}-{m:02}-{d:02}")
            );
        }
    }
}
