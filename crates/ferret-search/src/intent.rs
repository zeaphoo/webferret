//! Which engine pool answers this query.
//!
//! A query is classified into one of six verticals before any engine is chosen, and the vertical
//! decides the engine set — so a misclassification does not tune the answer, it replaces it.
//! `docs/spec/intent.md` is the written form of every rule and its order; this file follows it.
//!
//! The order is the algorithm, and three of its consequences are worth stating where the code is:
//!
//! * `papers` beats everything — a citation signal means literature even beside a code host.
//! * A language name is not code on its own. It needs a how-to verb beside it.
//! * An error token **suppresses `docs`** and does not promote `code`: a debugging query belongs in
//!   issue trackers, not in a manual, and the token is a symptom rather than a request for examples.
//!
//! An earlier version of this file was conservative on purpose ("leaving `general` needs a strong
//! signal"). That is a defensible engineering position and the wrong one for a compatibility-focused port: the
//! reference's thresholds decide which pool answers, so every deviation is a whole engine set.

use std::sync::OnceLock;

use ferret_core::Vertical;

use crate::patterns::{Groups, Pattern};

/// Words that mean the caller wants literature.
const PAPERS: &str =
    r"\b(arxiv|paper|cite|citation|doi|preprint|whitepaper|journal|pubmed|proceedings)\b";
/// Signals that are code and nothing else.
const CODE_HARD: &str = r"\b(github|pull request|pr #|commit|stack overflow|stackoverflow|compile error|typeerror|traceback|exception)\b";
/// A language name. Not enough on its own — it needs a how-to verb beside it.
const LANGUAGE: &str =
    r"\b(python|typescript|javascript|rust|go|c\+\+|npm|cargo|pip|regex|sql|bash)\b";
/// The verb half of the same rule.
const HOW_TO: &str = r"\b(error|fix|debug|compile)\b";
/// A phrasing that asks for reference material.
const DOCS: &str =
    r"(how to|tutorial|reference|api|documentation|docs for|mdn|devdocs|guide|getting started)";
/// The word that asks for learning material, matched without a boundary so `learning` counts too.
const LEARN: &str = r"learn";
/// Words that mean "the web right now".
///
/// Bare years are deliberately absent: `vector database choice 2026` routed to a news feed and came
/// back with a logistics company. A year is a date; a word has to ask for something recent.
const NEWS: &str =
    r"\b(latest|today|yesterday|this week|news|breaking|recent|update|announcement)\b";

/// The strict error-token family, which is the one that drives routing.
const ERRNO: &str = r"\bE[A-Z]{3,}\b";
const UNDERSCORE_CODE: &str = r"\b[A-Z][A-Z0-9]*_[A-Z0-9_]+\b";
const CODE_WITH_NUMBER: &str = r"\b[A-Z]{3,}\s+\d{2,}\b";
const ERROR_CLASS: &str = r"\b[A-Z][a-z]+(?:[A-Z][a-z]+)*(?:Error|Exception|Warning)\b";

/// The broad family, used only for quoting a token as one atom into an engine query.
const QUOTE_TOKEN: &str =
    r"\b[A-Z][A-Z0-9_]{4,}\b|\b[A-Z][a-z]+(?:[A-Z][a-z]+)*(?:Error|Exception|Warning)\b";

const MIN_YEAR: i64 = 1990;
const MAX_YEAR: i64 = 2099;
const MS_PER_DAY: i64 = 86_400_000;

/// Every pattern the classifier needs, compiled on first use.
struct Rules {
    papers: Pattern,
    code_hard: Pattern,
    language: Pattern,
    how_to: Pattern,
    docs: Pattern,
    learn: Pattern,
    news: Pattern,
    errno: Pattern,
    underscore_code: Pattern,
    code_with_number: Pattern,
    error_class: Pattern,
    quote_token: Pattern,
}

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| Rules {
        papers: Pattern::insensitive(PAPERS),
        code_hard: Pattern::insensitive(CODE_HARD),
        language: Pattern::insensitive(LANGUAGE),
        how_to: Pattern::insensitive(HOW_TO),
        docs: Pattern::insensitive(DOCS),
        learn: Pattern::insensitive(LEARN),
        news: Pattern::insensitive(NEWS),
        errno: Pattern::sensitive(ERRNO),
        underscore_code: Pattern::sensitive(UNDERSCORE_CODE),
        code_with_number: Pattern::sensitive(CODE_WITH_NUMBER),
        error_class: Pattern::sensitive(ERROR_CLASS),
        quote_token: Pattern::sensitive(QUOTE_TOKEN),
    })
}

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
/// Deliberately not "any all-caps word". A broad rule caught `HTTPS` and `README` once, and a query
/// about HTTPS certificates was routed to a debugging pool. This predicate drives routing, so it is
/// the strict one; [`extract_error_tokens`] is the broad family.
pub fn query_has_error_token(query: &str) -> bool {
    if query.is_empty() {
        return false;
    }
    let rules = rules();
    rules.errno.is_match(query)
        || rules.underscore_code.is_match(query)
        || rules.code_with_number.is_match(query)
        || rules.error_class.is_match(query)
}

/// Every quotable code token, in order.
///
/// Broad on purpose: quoting an ordinary acronym as one atom is harmless, and this family never
/// changes routing.
pub fn extract_error_tokens(query: &str) -> Vec<String> {
    if query.is_empty() {
        return Vec::new();
    }
    rules()
        .quote_token
        .all(query)
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// What the query is asking for, before any engine is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Papers,
    Code,
    Docs,
    News,
    General,
}

impl Shape {
    fn vertical(self) -> Vertical {
        match self {
            Shape::Papers => Vertical::Papers,
            Shape::Code => Vertical::Code,
            Shape::Docs => Vertical::Docs,
            Shape::News => Vertical::News,
            Shape::General => Vertical::General,
        }
    }
}

/// The ordered rules of `docs/spec/intent.md`, as one function.
///
/// One `if`/`else if` chain rather than a table of closures: the conditions are pairs and negations
/// of each other (`language && verb`, `docs && !error`), and a table would hide which of them must
/// hold together.
fn shape_of(query: &str, error_token: bool, date_hint: bool, date_bound: bool) -> Shape {
    let rules = rules();
    if rules.papers.is_match(query) {
        Shape::Papers
    } else if rules.code_hard.is_match(query)
        || (rules.language.is_match(query) && rules.how_to.is_match(query))
    {
        Shape::Code
    } else if !error_token && (rules.docs.is_match(query) || rules.learn.is_match(query)) {
        Shape::Docs
    } else if rules.news.is_match(query) || date_bound || date_hint {
        Shape::News
    } else {
        Shape::General
    }
}

/// Classify a query, with a caller override and an injected clock.
///
/// No caller date bound: this is the entry point that takes none. Use [`resolve`] where a caller's
/// `from`/`to` can exist.
pub fn classify_at(
    query: &str,
    hint: Option<Vertical>,
    now: Offset,
) -> (Vertical, Option<DateHint>) {
    classify(query, hint, now, false)
}

fn classify(
    query: &str,
    hint: Option<Vertical>,
    now: Offset,
    date_bound: bool,
) -> (Vertical, Option<DateHint>) {
    let date_hint = parse_date_hint(query, now);
    if let Some(hint) = hint {
        return (hint, date_hint);
    }
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return (Vertical::General, None);
    }
    let shape = shape_of(
        trimmed,
        query_has_error_token(trimmed),
        date_hint.is_some(),
        date_bound,
    );
    (shape.vertical(), date_hint)
}

/// Classify with the real clock.
///
/// `date_bound` is the caller's own `from`/`to`, which routes to news even when the query text says
/// nothing about time: a caller who bounded the result set by date has asked for recent material.
pub fn resolve(query: &str, date_bound: bool, override_vertical: Option<Vertical>) -> Vertical {
    classify(query, override_vertical, Offset::now(), date_bound).0
}

/// One recognised date form: a pattern and what a match to it produces.
struct DateForm {
    pattern: &'static str,
    kind: DateKind,
}

/// How to read the groups of a date pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DateKind {
    /// Two years: an inclusive span. A reversed or out-of-window span is **no hint at all**.
    Span,
    /// One year as a lower bound.
    Since,
    /// One year as an upper bound, exclusive — written as December 31 of the year before.
    Before,
    /// A count and a unit, back from now.
    Ago,
    /// A single day, this many days back from now.
    Day(i64),
    /// A number of days back from now, open at the end.
    Back(i64),
    /// January 1 of the current year.
    StartOfYear,
}

/// Every form the parser recognises, in the order it is tried.
///
/// The order is load-bearing: a two-year span must be read before a single year gets a chance to
/// match its second half and produce a one-sided bound.
const DATE_FORMS: &[DateForm] = &[
    DateForm {
        pattern: r"\bbetween\s+(\d{4})\s+and\s+(\d{4})\b",
        kind: DateKind::Span,
    },
    DateForm {
        pattern: r"\bfrom\s+(\d{4})\s+to\s+(\d{4})\b",
        kind: DateKind::Span,
    },
    DateForm {
        pattern: r"\bsince\s+(\d{4})\b",
        kind: DateKind::Since,
    },
    DateForm {
        pattern: r"\b(?:in|after|starting)\s+(\d{4})\b",
        kind: DateKind::Since,
    },
    DateForm {
        pattern: r"\bbefore\s+(\d{4})\b",
        kind: DateKind::Before,
    },
    DateForm {
        pattern: r"\blast\s+(\d+)\s+(days?|weeks?|months?|years?)\b",
        kind: DateKind::Ago,
    },
    DateForm {
        pattern: r"\bpast\s+(\d+)\s+(days?|weeks?|months?|years?)\b",
        kind: DateKind::Ago,
    },
    DateForm {
        pattern: r"\btoday\b",
        kind: DateKind::Day(0),
    },
    DateForm {
        pattern: r"\byesterday\b",
        kind: DateKind::Day(1),
    },
    DateForm {
        pattern: r"\bthis\s+week\b",
        kind: DateKind::Back(7),
    },
    DateForm {
        pattern: r"\bthis\s+month\b",
        kind: DateKind::Back(30),
    },
    DateForm {
        pattern: r"\bthis\s+year\b",
        kind: DateKind::StartOfYear,
    },
];

/// The date range the query asks for, if any.
pub fn parse_date_hint(query: &str, now: Offset) -> Option<DateHint> {
    if query.is_empty() {
        return None;
    }
    static DATE_PATTERNS: OnceLock<Vec<Pattern>> = OnceLock::new();
    let patterns = DATE_PATTERNS.get_or_init(|| {
        DATE_FORMS
            .iter()
            .map(|form| Pattern::insensitive(form.pattern))
            .collect()
    });

    for (form, pattern) in DATE_FORMS.iter().zip(patterns) {
        // Matched first, because three of the forms have no groups to capture — `today` is a day,
        // not a value, and asking it for group 1 would have skipped it.
        if !pattern.is_match(query) {
            continue;
        }
        match form.kind {
            // A matched span is final even when it is unusable: falling through would read its
            // second year as a one-sided bound.
            DateKind::Span => return pattern.groups(query).as_ref().and_then(span),
            DateKind::Since => {
                return pattern
                    .groups(query)
                    .as_ref()
                    .and_then(year)
                    .map(|y| DateHint::from(stamp(y, 1, 1)));
            }
            DateKind::Before => {
                return pattern
                    .groups(query)
                    .as_ref()
                    .and_then(year)
                    .map(|y| DateHint {
                        from_date: None,
                        to_date: Some(format!("{:04}-12-31", y - 1)),
                    });
            }
            // A count that cannot be read, or a non-positive one, is not a hint — but a later form
            // may still match, so this one only ends its own turn.
            DateKind::Ago => {
                if let Some(hint) = pattern
                    .groups(query)
                    .as_ref()
                    .and_then(|groups| ago(groups, now))
                {
                    return Some(hint);
                }
            }
            DateKind::Day(back) => {
                let day = now.minus_days(back);
                return Some(DateHint::range(day.clone(), day));
            }
            DateKind::Back(days) => return Some(DateHint::from(now.minus_days(days))),
            DateKind::StartOfYear => return Some(DateHint::from(stamp(now.year(), 1, 1))),
        }
    }
    None
}

/// An inclusive two-year span, or nothing.
fn span(groups: &Groups) -> Option<DateHint> {
    let from = year_at(groups, 1)?;
    let to = year_at(groups, 2)?;
    (from <= to).then(|| DateHint::range(stamp(from, 1, 1), stamp(to, 12, 31)))
}

/// A single year, when it is in the window this parser accepts.
fn year(groups: &Groups) -> Option<i64> {
    year_at(groups, 1)
}

fn year_at(groups: &Groups, index: usize) -> Option<i64> {
    let year: i64 = groups.get(index)?.parse().ok()?;
    valid_year(year).then_some(year)
}

/// `N` units back from now, where a month is thirty days and a year is 365.
fn ago(groups: &Groups, now: Offset) -> Option<DateHint> {
    let count: i64 = groups.get(1)?.parse().ok()?;
    if count <= 0 {
        return None;
    }
    let unit = groups.get(2)?.to_lowercase();
    let days = if unit.starts_with("day") {
        count
    } else if unit.starts_with("week") {
        7 * count
    } else if unit.starts_with("month") {
        30 * count
    } else if unit.starts_with("year") {
        365 * count
    } else {
        return None;
    };
    Some(DateHint::from(now.minus_days(days)))
}

fn valid_year(year: i64) -> bool {
    (MIN_YEAR..=MAX_YEAR).contains(&year)
}

fn stamp(year: i64, month: i64, day: i64) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

/// A clock, in milliseconds since the epoch.
///
/// Injected rather than read, so "last 3 days" is testable and a test does not depend on the day it
/// runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offset(pub i64);

impl Offset {
    pub fn now() -> Self {
        Self(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis() as i64)
                .unwrap_or(0),
        )
    }

    pub fn from_ymd(year: i64, month: i64, day: i64) -> Self {
        Self(civil::days_from_ymd(year, month, day) * MS_PER_DAY)
    }

    fn minus_days(self, days: i64) -> String {
        self.plus_days(-days).ymd()
    }

    /// `YYYY-MM-DD`, `days` before now, UTC.
    ///
    /// Public because `search`'s `time_range` resolves to the same window form, and two
    /// calendar helpers would eventually disagree about a month's length.
    pub fn days_ago(self, days: i64) -> String {
        self.minus_days(days)
    }

    fn plus_days(self, days: i64) -> Self {
        Self(self.0 + days * MS_PER_DAY)
    }

    /// `YYYY-MM-DD`, UTC.
    fn ymd(self) -> String {
        let (year, month, day) = civil::ymd_from_days(self.0.div_euclid(MS_PER_DAY));
        stamp(year, month, day)
    }

    fn year(self) -> i64 {
        civil::ymd_from_days(self.0.div_euclid(MS_PER_DAY)).0
    }
}

/// Calendar arithmetic over whole days.
///
/// Both directions are kept together because they are inverses: the round trip is tested, and a
/// reader who changes one has to see the other. Days are counted from 1970-01-01, and the algorithm
/// is the standard era-based one — an era is 400 years, which is exactly 146 097 days.
mod civil {
    const DAYS_PER_ERA: i64 = 146_097;
    /// Days from 0000-03-01 to 1970-01-01.
    const EPOCH_SHIFT: i64 = 719_468;

    pub fn days_from_ymd(year: i64, month: i64, day: i64) -> i64 {
        // March is month zero, so the leap day falls at the end of the year and needs no special
        // case.
        let year = year - i64::from(month <= 2);
        let era = if year >= 0 { year } else { year - 399 } / 400;
        let year_of_era = year - era * 400;
        let month_from_march = (month + 9) % 12;
        let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * DAYS_PER_ERA + day_of_era - EPOCH_SHIFT
    }

    pub fn ymd_from_days(days: i64) -> (i64, i64, i64) {
        let shifted = days + EPOCH_SHIFT;
        let era = if shifted >= 0 {
            shifted
        } else {
            shifted - (DAYS_PER_ERA - 1)
        } / DAYS_PER_ERA;
        let day_of_era = shifted - era * DAYS_PER_ERA;
        // The year within the era, from the day within it. The last term is the era length minus
        // one, not the era length: it is the count of the century leap days *before* this point,
        // and it is the term that is easiest to get wrong — using the era length shifts 2000-02-29
        // to 2000-03-01.
        let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524
            - day_of_era / (DAYS_PER_ERA - 1))
            / 365;
        let year = year_of_era + era * 400;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let month_from_march = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
        let month = if month_from_march < 10 {
            month_from_march + 3
        } else {
            month_from_march - 9
        };
        (if month <= 2 { year + 1 } else { year }, month, day)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Offset {
        Offset::from_ymd(2026, 6, 15)
    }

    fn vertical(query: &str) -> Vertical {
        classify_at(query, None, now()).0
    }

    #[test]
    fn ordinary_queries_stay_general() {
        for query in [
            "rust async runtime",
            "postgres logical replication",
            "kubernetes pod eviction",
            "how does TLS 1.3 handshake work",
            "https certificate renewal",
            "sqlite wal mode",
        ] {
            assert_eq!(vertical(query), Vertical::General, "{query}");
        }
    }

    #[test]
    fn a_paper_signal_wins_over_everything() {
        assert_eq!(vertical("arxiv transformer attention"), Vertical::Papers);
        assert_eq!(vertical("doi 10.1000 preprint"), Vertical::Papers);
        // The order is the rule, even beside a hard code signal.
        assert_eq!(vertical("github paper citation doi"), Vertical::Papers);
    }

    #[test]
    fn a_hard_code_signal_is_code() {
        assert_eq!(vertical("github actions cache"), Vertical::Code);
        assert_eq!(vertical("stack overflow rust lifetime"), Vertical::Code);
        assert_eq!(vertical("traceback in django"), Vertical::Code);
    }

    /// The rule is a pair: a language alone says nothing about intent.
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
        // Matched without a word boundary, so the inflected form counts too.
        assert_eq!(vertical("learn rust"), Vertical::Docs);
    }

    /// The case the strict predicate exists for: an error token must not be sent to a manual.
    #[test]
    fn an_error_token_suppresses_docs_rather_than_promoting_code() {
        assert_eq!(vertical("ENOENT api reference"), Vertical::General);
        assert_eq!(vertical("SQLSTATE 23505 duplicate key"), Vertical::General);
        // `TypeError` is also a hard code signal, and code is tried before docs — so this one is
        // code. Kept because it is where the two rules overlap and the order decides.
        assert_eq!(vertical("TypeError guide"), Vertical::Code);
    }

    #[test]
    fn news_words_and_dates_route_to_news() {
        assert_eq!(vertical("latest rust release notes"), Vertical::News);
        assert_eq!(vertical("breaking changes this week"), Vertical::News);
        // `in YYYY` is a recognised date form, so this is news...
        assert_eq!(vertical("rust in 2024"), Vertical::News);
        // ...while a bare year is not: it is a date, and only a word can ask for something recent.
        assert_eq!(vertical("vector database choice 2026"), Vertical::General);
        assert_eq!(vertical("rust release notes 2024"), Vertical::General);
    }

    #[test]
    fn a_caller_vertical_wins() {
        let (vertical, _) = classify_at("arxiv paper", Some(Vertical::Code), now());
        assert_eq!(vertical, Vertical::Code);
        assert_eq!(
            resolve("arxiv paper", false, Some(Vertical::Code)),
            Vertical::Code
        );
    }

    #[test]
    fn a_caller_date_bound_routes_to_news() {
        // Nothing in the text says "recent"; the caller bounded the result set by date.
        assert_eq!(resolve("sqlite wal mode", true, None), Vertical::News);
        assert_eq!(resolve("sqlite wal mode", false, None), Vertical::General);
    }

    #[test]
    fn an_empty_query_is_general_and_says_nothing_about_dates() {
        assert_eq!(classify_at("", None, now()).0, Vertical::General);
        assert_eq!(classify_at("   ", None, now()).1, None);
        assert_eq!(resolve("", true, None), Vertical::General);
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
        assert!(extract_error_tokens("").is_empty());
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
            parse_date_hint("in 2021", now()).unwrap(),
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
        assert_eq!(parse_date_hint("before 1800", now()), None);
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
        // A count of zero is not a window.
        assert_eq!(parse_date_hint("last 0 days", now()), None);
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
            parse_date_hint("this month", now()).unwrap(),
            DateHint::from("2026-05-16")
        );
        assert_eq!(
            parse_date_hint("this year", now()).unwrap(),
            DateHint::from("2026-01-01")
        );
    }

    #[test]
    fn a_span_is_read_before_its_second_year() {
        // If `in YYYY` were tried first, this would be a one-sided bound on 2023.
        assert_eq!(
            parse_date_hint("between 2020 and 2023", now()).unwrap(),
            DateHint::range("2020-01-01", "2023-12-31")
        );
    }

    #[test]
    fn a_date_in_the_query_routes_to_news() {
        let (vertical, hint) = classify_at("rust releases last 3 days", None, now());
        assert_eq!(vertical, Vertical::News);
        assert!(hint.is_some());
    }

    #[test]
    fn the_civil_calendar_round_trips() {
        for (year, month, day) in [
            (1970, 1, 1),
            (2026, 6, 15),
            (1999, 12, 31),
            (2099, 2, 28),
            (2000, 2, 29),
            (1990, 1, 1),
        ] {
            let offset = Offset::from_ymd(year, month, day);
            assert_eq!(offset.ymd(), stamp(year, month, day));
            assert_eq!(offset.year(), year);
        }
        assert_eq!(Offset::from_ymd(1970, 1, 1).0, 0);
    }
}
