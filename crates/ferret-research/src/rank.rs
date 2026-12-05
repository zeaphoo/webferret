//! Merging raw engine results and re-ranking them, transcribed from the reference's
//! `search/dedup.ts`, `search/rerank.ts` and `search/reranker/*`.
//!
//! # Why research has its own ranking
//!
//! `search` fuses every engine's list by reciprocal rank and normalises. Research does not: it
//! merges on **URL**, keeps each page's highest score, counts how many engines agreed, and then
//! applies three additive/multiplicative boosts. That is a different question — "which documents
//! do the engines independently vouch for" rather than "what order did they come back in" — and
//! the reference asks it, so this port does too.
//!
//! # What the score is, and what that costs
//!
//! The reference's per-engine `relevance_score` is whatever that adapter computes. This port's
//! adapters do not produce one — the RRF fusion derives it from rank — so the score here is
//! `1 / (60 + rank)`, this project's own fusion constant. Absolute values therefore differ from
//! the reference's, which matters in exactly one place: the score floor. The reference's captured
//! research ran with a cross-encoder, whose logits go negative; rank-derived scores never do, so
//! the `< 0` gate never fires here. That is also true of the reference **without** a reranker —
//! its passthrough keeps non-negative engine scores — so this is the keyless behaviour, not an
//! invention.
//!
//! # The reranker itself
//!
//! Not ported. When it is unavailable the reference still applies all three boosts and sorts, so
//! that is the whole path here, and the boosts are transcribed rather than approximated: they are
//! what decides which pages a brief is built from.

use std::collections::HashMap;
use std::sync::LazyLock;

use ferret_store::normalize_url;

/// One page, after merging. The unit every later stage works on.
#[derive(Debug, Clone, PartialEq)]
pub struct MergedResult {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub relevance_score: f64,
    pub engines: Vec<String>,
    pub published_date: Option<String>,
}

/// What an adapter reported, before merging.
#[derive(Debug, Clone, PartialEq)]
pub struct RawHit {
    pub engine: String,
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub relevance_score: f64,
    pub published_date: Option<String>,
}

/// RRF's constant, reused as the rank→score map so the two ranking paths agree on scale.
pub const RRF_K: f64 = 60.0;

/// A page's score from its position in one engine's list.
pub fn rank_score(rank: u32) -> f64 {
    1.0 / (RRF_K + rank as f64)
}

/// Merge on the normalised URL: highest score wins, engines accumulate, first spelling wins.
pub fn deduplicate(results: Vec<RawHit>) -> Vec<MergedResult> {
    let mut order: Vec<String> = Vec::new();
    let mut by_key: HashMap<String, MergedResult> = HashMap::new();

    for raw in results {
        let key = normalize_url(&raw.url);
        match by_key.get_mut(&key) {
            Some(existing) => {
                if raw.relevance_score > existing.relevance_score {
                    existing.relevance_score = raw.relevance_score;
                    existing.title = raw.title.clone();
                    existing.snippet = raw.snippet.clone();
                }
                if raw.published_date.is_some() && existing.published_date.is_none() {
                    existing.published_date = raw.published_date.clone();
                }
                if !existing.engines.iter().any(|e| e == &raw.engine) {
                    existing.engines.push(raw.engine.clone());
                }
            }
            None => {
                order.push(key.clone());
                by_key.insert(
                    key,
                    MergedResult {
                        title: raw.title,
                        url: raw.url,
                        snippet: raw.snippet,
                        relevance_score: raw.relevance_score,
                        engines: vec![raw.engine],
                        published_date: raw.published_date,
                    },
                );
            }
        }
    }

    let mut merged: Vec<MergedResult> = order
        .into_iter()
        .filter_map(|key| by_key.remove(&key))
        .collect();
    merged.sort_by(|a, b| {
        b.relevance_score
            .partial_cmp(&a.relevance_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    merged
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_lowercase()))
}

fn normalize_domain(domain: &str) -> String {
    domain
        .trim_end_matches('/')
        .to_lowercase()
        .trim_start_matches("www.")
        .to_string()
}

fn domain_matches(hostname: &str, domain: &str) -> bool {
    let normalized = normalize_domain(domain);
    hostname == normalized || hostname.ends_with(&format!(".{normalized}"))
}

/// Include/exclude by host, matching on label boundaries so `notexample.com` is not
/// `example.com`.
pub fn filter_by_domains(
    results: Vec<MergedResult>,
    include: &[String],
    exclude: &[String],
) -> Vec<MergedResult> {
    if include.is_empty() && exclude.is_empty() {
        return results;
    }
    results
        .into_iter()
        .filter(|r| {
            let Some(host) = host_of(&r.url) else {
                return include.is_empty();
            };
            if !include.is_empty() && !include.iter().any(|d| domain_matches(&host, d)) {
                return false;
            }
            if exclude.iter().any(|d| domain_matches(&host, d)) {
                return false;
            }
            true
        })
        .collect()
}

/// Engines agreeing on a URL is evidence: `+0.05` for two, `+0.10` for three, capped at `+0.12`.
const CONSENSUS_BOOST: [(usize, f64); 3] = [(1, 0.0), (2, 0.05), (3, 0.10)];
const CONSENSUS_CAP: f64 = 0.12;

pub fn apply_consensus_boost(results: Vec<MergedResult>) -> Vec<MergedResult> {
    results
        .into_iter()
        .map(|mut r| {
            let unique = {
                let mut seen: Vec<String> = r.engines.iter().map(|e| e.to_lowercase()).collect();
                seen.sort();
                seen.dedup();
                seen.len()
            };
            let boost = if unique >= 4 {
                CONSENSUS_CAP
            } else {
                CONSENSUS_BOOST
                    .iter()
                    .find(|(n, _)| *n == unique)
                    .map(|(_, b)| *b)
                    .unwrap_or(0.0)
            };
            if boost > 0.0 {
                r.relevance_score = (r.relevance_score + boost).min(1.0);
            }
            r
        })
        .collect()
}

static RECENCY_TOKENS: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i)\b(recent|latest|new|just released|today|this week)\b").unwrap()
});
static YEAR: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\b(20\d{2})\b").unwrap());

/// Whether the question asks for freshness, so recency should be a factor at all.
pub fn has_recency_intent(query: &str, current_year: i32) -> bool {
    if RECENCY_TOKENS.is_match(query) {
        return true;
    }
    YEAR.find_iter(query)
        .filter_map(|m| m.as_str().parse::<i32>().ok())
        .any(|y| y >= current_year)
}

/// A publication date inside the window multiplies, it does not add: `1.5` for a week,
/// `1.3` for a month, `1.1` for a quarter. An unparseable date is not evidence of staleness.
pub fn recency_factor(published_date: Option<&str>, now_epoch_ms: i64) -> f64 {
    let Some(date) = published_date else {
        return 1.0;
    };
    let Some(stamp) = ferret_store::timestamp::parse(date) else {
        return 1.0;
    };
    let published_ms = stamp.unix_timestamp() * 1000;
    let age_days = (now_epoch_ms - published_ms) as f64 / (1000.0 * 60.0 * 60.0 * 24.0);
    if age_days < 7.0 {
        1.5
    } else if age_days < 30.0 {
        1.3
    } else if age_days < 90.0 {
        1.1
    } else {
        1.0
    }
}

pub fn apply_recency_boost(
    query: &str,
    results: Vec<MergedResult>,
    current_year: i32,
    now_epoch_ms: i64,
) -> Vec<MergedResult> {
    if !has_recency_intent(query, current_year) {
        return results;
    }
    results
        .into_iter()
        .map(|mut r| {
            let factor = recency_factor(r.published_date.as_deref(), now_epoch_ms);
            if factor != 1.0 {
                r.relevance_score *= factor;
            }
            r
        })
        .collect()
}

/// Documentation hosts the reference boosts by name — a curated list of "the docs for X".
const KNOWN_DOCS_HOSTS: &[&str] = &[
    "docs.python.org",
    "developer.mozilla.org",
    "kubernetes.io",
    "cloud.google.com",
    "aws.amazon.com",
    "docs.aws.amazon.com",
    "learn.microsoft.com",
    "docs.microsoft.com",
    "developer.apple.com",
    "docs.docker.com",
    "docs.npmjs.com",
    "docs.github.com",
    "docs.anthropic.com",
];

/// Subject → its canonical domains. Matched against the question's own words.
const KNOWN_SUBJECT_DOMAIN: &[(&str, &[&str])] = &[
    ("redis", &["redis.io", "redis.com"]),
    ("postgres", &["postgresql.org", "neon.tech"]),
    ("postgresql", &["postgresql.org", "neon.tech"]),
    ("pg", &["postgresql.org", "neon.tech", "edb.com"]),
    ("neon", &["neon.tech"]),
    ("pgedge", &["pgedge.com"]),
    ("cockroachdb", &["cockroachlabs.com"]),
    ("cockroach", &["cockroachlabs.com"]),
    ("supabase", &["supabase.com", "supabase.io"]),
    ("mysql", &["mysql.com", "dev.mysql.com"]),
    ("python", &["python.org", "docs.python.org"]),
    ("react", &["react.dev", "reactjs.org"]),
    ("nextjs", &["nextjs.org"]),
    ("vue", &["vuejs.org"]),
    ("angular", &["angular.io", "angular.dev"]),
    ("node", &["nodejs.org"]),
    ("nodejs", &["nodejs.org"]),
    ("rust", &["rust-lang.org", "doc.rust-lang.org"]),
    ("go", &["go.dev", "golang.org"]),
    ("golang", &["go.dev", "golang.org"]),
    ("typescript", &["typescriptlang.org"]),
    ("javascript", &["developer.mozilla.org"]),
    ("anthropic", &["anthropic.com", "docs.anthropic.com"]),
    ("openai", &["openai.com", "platform.openai.com"]),
    ("google", &["google.com", "cloud.google.com"]),
    ("microsoft", &["microsoft.com", "learn.microsoft.com"]),
    ("apple", &["apple.com", "developer.apple.com"]),
    ("github", &["github.com", "docs.github.com"]),
    ("gitlab", &["gitlab.com"]),
    ("docker", &["docker.com", "docs.docker.com"]),
    ("kubernetes", &["kubernetes.io"]),
    ("k8s", &["kubernetes.io"]),
    ("aws", &["aws.amazon.com", "docs.aws.amazon.com"]),
    ("azure", &["azure.microsoft.com", "learn.microsoft.com"]),
    ("gcp", &["cloud.google.com"]),
    ("npm", &["npmjs.com", "docs.npmjs.com"]),
    ("pnpm", &["pnpm.io"]),
    ("yarn", &["yarnpkg.com"]),
    (
        "mcp",
        &[
            "modelcontextprotocol.io",
            "spec.modelcontextprotocol.io",
            "docs.anthropic.com",
        ],
    ),
    ("sqlite", &["sqlite.org"]),
    ("duckdb", &["duckdb.org"]),
    ("tokio", &["tokio.rs", "docs.rs"]),
];

const AUTHORITY_STOPWORDS: &[&str] = &[
    "the", "a", "an", "what", "is", "are", "was", "were", "how", "why", "when", "where", "who",
    "do", "does", "did", "for", "of", "to", "in", "on", "with", "and", "or", "but", "as", "at",
    "by", "from", "into", "about", "than", "this", "that", "these", "those", "it", "its", "be",
    "been", "has", "have", "had", "can", "could", "should", "would", "may", "might", "must",
    "will", "shall", "i", "you", "we", "they", "he", "she", "them", "my", "your", "our", "their",
    "latest", "current", "newest", "recent", "best", "top", "most",
];

fn subjects_in(query: &str) -> Vec<&'static str> {
    let lowered = query.to_lowercase();
    let tokens: Vec<String> = lowered
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| (2..=16).contains(&t.len()) && !AUTHORITY_STOPWORDS.contains(t))
        .map(str::to_string)
        .collect();
    let mut subjects = Vec::new();
    for (subject, _) in KNOWN_SUBJECT_DOMAIN {
        if tokens.iter().any(|t| t == subject) && !subjects.contains(subject) {
            subjects.push(*subject);
        }
    }
    subjects
}

/// The TLD bonus: a `.io`, `.org`, `.dev`, `.edu` or `.gov` host gets a small additive lift.
fn tld_bonus(host: &str) -> f64 {
    for tld in [".io", ".org", ".dev", ".edu", ".gov"] {
        if host.ends_with(tld) {
            return 0.04;
        }
    }
    0.0
}

/// Boost pages on the canonical domain of something the question names, plus docs hosts and
/// authoritative TLDs.
///
/// Additive, and small: the base a rank-derived score sits on is ~0.016, so a large bonus would
/// not re-order anything — it would replace the ranking.
pub fn apply_authority_boost(query: &str, results: Vec<MergedResult>) -> Vec<MergedResult> {
    let subjects = subjects_in(query);
    let canonical: Vec<&str> = subjects
        .iter()
        .flat_map(|s| {
            KNOWN_SUBJECT_DOMAIN
                .iter()
                .find(|(name, _)| name == s)
                .map(|(_, domains)| domains.iter().copied())
                .unwrap_or_default()
        })
        .collect();

    results
        .into_iter()
        .map(|mut r| {
            let Some(host) = host_of(&r.url) else {
                return r;
            };
            let host = host.trim_start_matches("www.").to_string();
            let mut boost = 0.0;
            if canonical.iter().any(|d| domain_matches(&host, d)) {
                boost += 0.10;
            }
            if KNOWN_DOCS_HOSTS.contains(&host.as_str()) {
                boost += 0.06;
            }
            boost += tld_bonus(&host);
            if boost > 0.0 {
                r.relevance_score += boost;
            }
            r
        })
        .collect()
}

/// The whole pass, in the reference's order: consensus, then authority, then recency, then sort.
pub fn rerank(
    query: &str,
    results: Vec<MergedResult>,
    current_year: i32,
    now_epoch_ms: i64,
) -> Vec<MergedResult> {
    let mut out = apply_consensus_boost(results);
    out = apply_authority_boost(query, out);
    out = apply_recency_boost(query, out, current_year, now_epoch_ms);
    out.sort_by(|a, b| {
        b.relevance_score
            .partial_cmp(&a.relevance_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(engine: &str, url: &str, score: f64) -> RawHit {
        RawHit {
            engine: engine.to_string(),
            title: format!("{url} title"),
            url: url.to_string(),
            snippet: "snippet".to_string(),
            relevance_score: score,
            published_date: None,
        }
    }

    #[test]
    fn merging_keeps_the_highest_score_and_counts_the_engines() {
        let merged = deduplicate(vec![
            hit("bing", "https://example.com/a?utm_source=x", 0.2),
            hit("duckduckgo", "https://example.com/a", 0.5),
            hit("bing", "https://example.com/b", 0.9),
        ]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].url, "https://example.com/b", "sorted by score");
        let a = merged.iter().find(|m| m.url.contains("/a")).unwrap();
        assert_eq!(a.relevance_score, 0.5);
        // The tracking parameter normalises away, so the two spellings are one page.
        assert_eq!(a.engines, vec!["bing", "duckduckgo"]);
    }

    #[test]
    fn a_repeated_engine_does_not_count_twice() {
        let merged = deduplicate(vec![
            hit("bing", "https://example.com/a", 0.2),
            hit("bing", "https://example.com/a", 0.1),
        ]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].engines, vec!["bing"]);
    }

    #[test]
    fn consensus_raises_a_score_by_engine_count_and_caps() {
        let base = vec![
            MergedResult {
                title: "t".into(),
                url: "https://example.com/a".into(),
                snippet: String::new(),
                relevance_score: 0.1,
                engines: vec!["bing".into()],
                published_date: None,
            },
            MergedResult {
                title: "t".into(),
                url: "https://example.com/b".into(),
                snippet: String::new(),
                relevance_score: 0.1,
                engines: vec!["bing".into(), "ddg".into()],
                published_date: None,
            },
        ];
        let boosted = apply_consensus_boost(base);
        assert_eq!(boosted[0].relevance_score, 0.1, "one engine is no evidence");
        assert!((boosted[1].relevance_score - 0.15).abs() < 1e-9);
    }

    #[test]
    fn the_score_never_exceeds_one() {
        let base = vec![MergedResult {
            title: "t".into(),
            url: "https://example.com/a".into(),
            snippet: String::new(),
            relevance_score: 0.99,
            engines: vec!["a".into(), "b".into(), "c".into(), "d".into()],
            published_date: None,
        }];
        assert_eq!(apply_consensus_boost(base)[0].relevance_score, 1.0);
    }

    #[test]
    fn recency_applies_only_when_the_question_asks_for_it() {
        let now = 1_700_000_000_000;
        let recent = (now / 1000) - 3600;
        let date = ferret_store::timestamp::format_ms(recent * 1000);
        let result = MergedResult {
            title: "t".into(),
            url: "https://example.com/a".into(),
            snippet: String::new(),
            relevance_score: 0.5,
            engines: vec!["bing".into()],
            published_date: Some(date),
        };
        let boosted = apply_recency_boost("latest sqlite release", vec![result.clone()], 2026, now);
        assert!(boosted[0].relevance_score > 0.5, "an hour old is 1.5x");
        let untouched = apply_recency_boost("sqlite wal mode", vec![result], 2026, now);
        assert_eq!(untouched[0].relevance_score, 0.5);
    }

    #[test]
    fn a_year_in_the_question_is_recency_intent() {
        assert!(has_recency_intent("postgres 2026 roadmap", 2026));
        assert!(!has_recency_intent("postgres 2019 roadmap", 2026));
        assert!(!has_recency_intent("postgres wal", 2026));
    }

    #[test]
    fn authority_prefers_the_subject_s_own_domain() {
        let query = "how does postgres btree work";
        let base = vec![
            MergedResult {
                title: "t".into(),
                url: "https://www.postgresql.org/docs/current/btree.html".into(),
                snippet: String::new(),
                relevance_score: 0.2,
                engines: vec!["bing".into()],
                published_date: None,
            },
            MergedResult {
                title: "t".into(),
                url: "https://random-blog.example/a".into(),
                snippet: String::new(),
                relevance_score: 0.2,
                engines: vec!["bing".into()],
                published_date: None,
            },
        ];
        let boosted = apply_authority_boost(query, base);
        let canonical = boosted
            .iter()
            .find(|r| r.url.contains("postgresql.org"))
            .unwrap();
        let other = boosted.iter().find(|r| r.url.contains("random")).unwrap();
        assert!(canonical.relevance_score > other.relevance_score);
        // `.org` also carries the TLD lift, so the two compounds.
        assert!(canonical.relevance_score > 0.28);
    }

    #[test]
    fn domain_filters_match_on_label_boundaries() {
        let base = vec![MergedResult {
            title: "t".into(),
            url: "https://notexample.com/a".into(),
            snippet: String::new(),
            relevance_score: 0.1,
            engines: vec!["bing".into()],
            published_date: None,
        }];
        assert!(
            filter_by_domains(base.clone(), &["example.com".into()], &[]).is_empty(),
            "notexample.com is not example.com"
        );
        assert_eq!(
            filter_by_domains(
                vec![MergedResult {
                    title: "t".into(),
                    url: "https://docs.example.com/a".into(),
                    ..base[0].clone()
                }],
                &["example.com".into()],
                &[]
            )
            .len(),
            1,
            "a subdomain matches"
        );
    }

    #[test]
    fn the_rank_score_matches_the_fusion_constant() {
        assert!((rank_score(0) - 1.0 / 60.0).abs() < 1e-12);
        assert!(rank_score(0) > rank_score(9));
    }
}
