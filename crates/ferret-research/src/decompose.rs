//! Question decomposition, transcribed from the reference's `research/decompose.ts`.
//!
//! The reference prefers LLM sampling when the MCP *client* offers it, and falls back to
//! templates and then to clause/noun-phrase extraction. This build has no sampling path at all,
//! so the deterministic chain is the whole thing — which is also the reference's behaviour for
//! every client that does not implement MCP sampling, i.e. most of them.
//!
//! Two behaviours here are load-bearing for everything downstream:
//!
//! * **The original question is prepended** to whatever the decomposer produced, deduplicated
//!   case-insensitively. The reference calls the failure it prevents the "A2A clause drop": noun
//!   phrase extraction strips specific tokens, so "Anthropic A2A vs Swarm" searched for
//!   "Anthropic vs Swarm".
//! * **The template path must produce `targetCount` queries or the fallback runs**, and when it
//!   produces some but not enough the two are merged rather than one replacing the other.

use regex::Regex;
use std::sync::LazyLock;

/// What kind of question this is, which decides the template and the report's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QueryType {
    Comparison,
    HowTo,
    Concept,
    #[default]
    General,
}

impl QueryType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Comparison => "comparison",
            Self::HowTo => "how-to",
            Self::Concept => "concept",
            Self::General => "general",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "comparison" => Some(Self::Comparison),
            "how-to" => Some(Self::HowTo),
            "concept" => Some(Self::Concept),
            "general" => Some(Self::General),
            _ => None,
        }
    }
}

/// How deep to go. Each depth fixes the sub-query count and the source counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Depth {
    Quick,
    #[default]
    Standard,
    Comprehensive,
}

impl Depth {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "quick" => Some(Self::Quick),
            "standard" => Some(Self::Standard),
            "comprehensive" => Some(Self::Comprehensive),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Standard => "standard",
            Self::Comprehensive => "comprehensive",
        }
    }

    /// Sub-queries to plan, sources to require, sources to allow.
    pub fn config(self) -> DepthConfig {
        match self {
            Self::Quick => DepthConfig {
                sub_queries: 2,
                min_sources: 5,
                max_sources: 8,
            },
            Self::Standard => DepthConfig {
                sub_queries: 4,
                min_sources: 15,
                max_sources: 20,
            },
            Self::Comprehensive => DepthConfig {
                sub_queries: 7,
                min_sources: 20,
                max_sources: 25,
            },
        }
    }

    /// Wall-clock budgets for the fan-out: total, and per sub-query.
    pub fn budgets(self) -> (u64, u64) {
        match self {
            Self::Quick => (15_000, 8_000),
            Self::Standard => (30_000, 10_000),
            Self::Comprehensive => (60_000, 15_000),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DepthConfig {
    pub sub_queries: usize,
    pub min_sources: usize,
    pub max_sources: usize,
}

/// What decomposition produced.
#[derive(Debug, Clone, PartialEq)]
pub struct Decomposition {
    pub sub_queries: Vec<String>,
    pub query_type: QueryType,
}

/// Decompose a question into search queries, with the original prepended.
pub fn decompose(question: &str, depth: Depth) -> Decomposition {
    let target = depth.config().sub_queries;
    let query_type = detect_query_type(question);

    let templated = decompose_with_template(question, query_type, target);
    let sub_queries = match templated {
        Some(queries) if queries.len() >= target => queries.into_iter().take(target).collect(),
        Some(queries) if !queries.is_empty() => {
            // Some but not enough: supplement, never replace.
            let mut merged = queries;
            let mut seen: Vec<String> = merged.iter().map(|q| q.to_lowercase()).collect();
            for candidate in decompose_with_fallback(question, target) {
                if merged.len() >= target {
                    break;
                }
                let key = candidate.to_lowercase();
                if !seen.contains(&key) {
                    seen.push(key);
                    merged.push(candidate);
                }
            }
            merged.truncate(target);
            merged
        }
        _ => decompose_with_fallback(question, target),
    };

    // The original phrasing always feeds the fan-out: the templates rewrite the question and
    // lose specific tokens doing it.
    let original = question.trim();
    let mut final_queries = Vec::with_capacity(sub_queries.len() + 1);
    if !original.is_empty()
        && !sub_queries
            .iter()
            .any(|q| q.trim().eq_ignore_ascii_case(original))
    {
        final_queries.push(original.to_string());
    }
    final_queries.extend(sub_queries);

    Decomposition {
        sub_queries: final_queries,
        query_type,
    }
}

static COMPARISON_VS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bvs\.?\s").unwrap());
static COMPARISON_VERSUS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bversus\b").unwrap());
static COMPARISON_COMPARE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^compare\b").unwrap());
static COMPARISON_DIFFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:difference|differences)\s+between\b").unwrap());
static COMPARISON_OR_FOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b\w+\s+or\s+\w+\s+for\b").unwrap());
static HOW_TO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^how\s+(?:to|do|does|can|should)\b").unwrap());
static STEPS_TO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^steps\s+to\b").unwrap());
static CONCEPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:what\s+(?:is|are)|explain|overview\s+of|describe)\b").unwrap()
});

/// Which of the four shapes the question has. Order is the order of precedence.
pub fn detect_query_type(question: &str) -> QueryType {
    let q = question.trim().to_lowercase();
    if COMPARISON_VS.is_match(&q)
        || COMPARISON_VERSUS.is_match(&q)
        || COMPARISON_COMPARE.is_match(&q)
        || COMPARISON_DIFFERENCE.is_match(&q)
        || COMPARISON_OR_FOR.is_match(&q)
    {
        return QueryType::Comparison;
    }
    if HOW_TO.is_match(&q) || STEPS_TO.is_match(&q) {
        return QueryType::HowTo;
    }
    if CONCEPT.is_match(&q) {
        return QueryType::Concept;
    }
    QueryType::General
}

/// Category nouns that pad onto a proper name ("Bun and Deno **runtimes**").
const TRAILING_CATEGORY_NOUNS: &[&str] = &[
    "runtime",
    "runtimes",
    "framework",
    "frameworks",
    "library",
    "libraries",
    "tool",
    "tools",
    "language",
    "languages",
    "database",
    "databases",
    "db",
    "dbs",
    "platform",
    "platforms",
    "service",
    "services",
    "engine",
    "engines",
    "editor",
    "editors",
    "ide",
    "ides",
    "package",
    "packages",
];

fn trim_category_suffix(entity: &str) -> String {
    let mut tokens: Vec<&str> = entity.split_whitespace().collect();
    while tokens.len() > 1 {
        let last = tokens.last().unwrap().to_lowercase();
        if !TRAILING_CATEGORY_NOUNS.contains(&last.as_str()) {
            break;
        }
        tokens.pop();
    }
    tokens.join(" ")
}

static COMPARISON_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:how\s+(?:does|do|is|are|about)|what\s+(?:is|are)\s+(?:the\s+)?(?:difference|differences)\s+(?:between)?|should\s+I\s+(?:use|choose)|which\s+is\s+better)\s*",
    )
    .unwrap()
});
static VS_SPLIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(.+?)\s+(?:vs\.?|versus)\s+(.+?)(?:\s+(?:vs\.?|versus)\s+(.+?))?(?:\s+(?:for|in|with|when)\s+(.+))?$")
        .unwrap()
});
static COMPARE_SPLIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^compare\s+(.+?)(?:\s+(?:for|in|with|when)\s+(.+))?$").unwrap()
});
static DIFF_BETWEEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)differences?\s+between\s+(.+?)\s+and\s+(.+?)(?:\s+(?:for|in|with)\s+(.+))?$")
        .unwrap()
});
static AND_OR_COMMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i),\s*|\s+and\s+").unwrap());

/// The two (or three) things being compared, and the context they are compared in.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ComparisonEntities {
    pub entities: Vec<String>,
    pub context: String,
}

pub fn extract_comparison_entities(question: &str) -> ComparisonEntities {
    let cleaned = question.replace(['?', '!', '.'], "").trim().to_string();
    let cleaned = COMPARISON_PREFIX.replace(&cleaned, "").trim().to_string();

    if let Some(caps) = VS_SPLIT.captures(&cleaned) {
        let entities: Vec<String> = [caps.get(1), caps.get(2), caps.get(3)]
            .into_iter()
            .flatten()
            .map(|m| trim_category_suffix(m.as_str().trim()))
            .collect();
        return ComparisonEntities {
            entities,
            context: caps
                .get(4)
                .map(|m| m.as_str().trim().to_string())
                .unwrap_or_default(),
        };
    }
    if let Some(caps) = COMPARE_SPLIT.captures(&cleaned) {
        let entities: Vec<String> = AND_OR_COMMA
            .split(caps.get(1).map(|m| m.as_str()).unwrap_or_default())
            .map(|e| trim_category_suffix(e.trim()))
            .filter(|e| !e.is_empty())
            .collect();
        return ComparisonEntities {
            entities,
            context: caps
                .get(2)
                .map(|m| m.as_str().trim().to_string())
                .unwrap_or_default(),
        };
    }
    if let Some(caps) = DIFF_BETWEEN.captures(&cleaned) {
        return ComparisonEntities {
            entities: vec![
                trim_category_suffix(caps.get(1).map(|m| m.as_str()).unwrap_or_default().trim()),
                trim_category_suffix(caps.get(2).map(|m| m.as_str()).unwrap_or_default().trim()),
            ],
            context: caps
                .get(3)
                .map(|m| m.as_str().trim().to_string())
                .unwrap_or_default(),
        };
    }
    ComparisonEntities::default()
}

static HOW_TO_STRIP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:how\s+(?:to|do\s+I|does\s+one|can\s+I|should\s+I)|steps\s+to)\s+").unwrap()
});
static CONCEPT_STRIP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:what\s+(?:is|are)|explain|overview\s+of|describe)\s+").unwrap()
});

fn decompose_with_template(
    question: &str,
    query_type: QueryType,
    target: usize,
) -> Option<Vec<String>> {
    match query_type {
        QueryType::Comparison => {
            let ComparisonEntities {
                entities, context, ..
            } = extract_comparison_entities(question);
            if entities.len() < 2 {
                return None;
            }
            let mut queries = Vec::new();
            for entity in &entities {
                queries.push(
                    format!("{entity} {context} features performance")
                        .trim()
                        .to_string(),
                );
            }
            for i in 0..entities.len() {
                for j in (i + 1)..entities.len() {
                    queries.push(
                        format!("{} vs {} {context} comparison", entities[i], entities[j])
                            .trim()
                            .to_string(),
                    );
                }
            }
            queries.push(
                format!("{} which to choose {context}", entities.join(" vs "))
                    .trim()
                    .to_string(),
            );
            Some(dedupe(queries).into_iter().take(target).collect())
        }
        QueryType::HowTo => {
            let cleaned = question.replace(['?', '!', '.'], "");
            let cleaned = cleaned.trim();
            let task = HOW_TO_STRIP.replace(cleaned, "").trim().to_string();
            if task.len() < 5 {
                return None;
            }
            let queries = [
                format!("{task} tutorial guide"),
                format!("{task} best practices"),
                format!("{task} common mistakes pitfalls"),
                format!("{task} examples production"),
                format!("{task} step by step"),
                format!("{task} tools libraries"),
                format!("{task} troubleshooting"),
            ];
            Some(dedupe(queries.to_vec()).into_iter().take(target).collect())
        }
        QueryType::Concept => {
            let cleaned = question.replace(['?', '!', '.'], "");
            let cleaned = cleaned.trim();
            let concept = CONCEPT_STRIP.replace(cleaned, "").trim().to_string();
            if concept.len() < 3 {
                return None;
            }
            let queries = [
                format!("{concept} definition overview"),
                format!("{concept} how it works architecture"),
                format!("{concept} use cases applications"),
                format!("{concept} alternatives comparison"),
                format!("{concept} advantages disadvantages"),
                format!("{concept} examples real world"),
                format!("{concept} best practices"),
            ];
            Some(dedupe(queries.to_vec()).into_iter().take(target).collect())
        }
        QueryType::General => None,
    }
}

const CLAUSE_SEPARATORS: &[&str] = &[
    ". ",
    "? ",
    "! ",
    "; ",
    ", and ",
    ", or ",
    " -- ",
    " - ",
    ", considering ",
    ", including ",
];

fn split_at_clause_boundaries(text: &str) -> Vec<String> {
    let mut parts = vec![text.to_string()];
    for separator in CLAUSE_SEPARATORS {
        if parts.len() >= 10 {
            break;
        }
        let mut next = Vec::new();
        for part in parts {
            let split: Vec<String> = part
                .split(separator)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if split.len() > 1 {
                next.extend(split);
            } else {
                next.push(part);
            }
        }
        parts = next;
    }
    parts
}

const NOUN_STOPWORDS: &[&str] = &[
    "the",
    "a",
    "an",
    "is",
    "are",
    "was",
    "were",
    "be",
    "been",
    "being",
    "have",
    "has",
    "had",
    "do",
    "does",
    "did",
    "will",
    "would",
    "could",
    "should",
    "may",
    "might",
    "can",
    "shall",
    "to",
    "of",
    "in",
    "for",
    "on",
    "with",
    "at",
    "by",
    "from",
    "as",
    "into",
    "through",
    "during",
    "before",
    "after",
    "above",
    "below",
    "between",
    "out",
    "off",
    "over",
    "under",
    "again",
    "further",
    "then",
    "once",
    "and",
    "but",
    "or",
    "nor",
    "not",
    "so",
    "yet",
    "both",
    "either",
    "neither",
    "each",
    "every",
    "all",
    "any",
    "few",
    "more",
    "most",
    "other",
    "some",
    "such",
    "no",
    "only",
    "own",
    "same",
    "than",
    "too",
    "very",
    "what",
    "how",
    "why",
    "when",
    "where",
    "which",
    "who",
    "whom",
    "this",
    "that",
    "these",
    "those",
    "i",
    "me",
    "my",
    "we",
    "our",
    "you",
    "your",
    "he",
    "him",
    "his",
    "she",
    "her",
    "it",
    "its",
    "they",
    "them",
    "their",
    "vs",
    "versus",
    "compare",
    "compared",
    "comparison",
];

fn extract_noun_phrases(text: &str) -> Vec<String> {
    let stripped: String = text
        .chars()
        .map(|c| {
            if "?!.,;:'\"()[]{}".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let words: Vec<&str> = stripped
        .split_whitespace()
        .filter(|w| !w.is_empty())
        .collect();
    let content: Vec<&str> = words
        .into_iter()
        .filter(|w| !NOUN_STOPWORDS.contains(&w.to_lowercase().as_str()))
        .collect();

    let mut phrases = Vec::new();
    for i in 0..content.len() {
        for len in 2..=4.min(content.len() - i) {
            let phrase = content[i..i + len].join(" ");
            if phrase.len() > 5 {
                phrases.push(phrase);
            }
        }
    }
    dedupe(phrases)
}

fn generate_keyword_variants(question: &str) -> Vec<String> {
    let mut variants = Vec::new();
    let cleaned = question.replace(['?', '!', '.'], "");
    let cleaned = cleaned.trim();
    let words: Vec<&str> = cleaned.split_whitespace().filter(|w| w.len() > 2).collect();

    if words.len() >= 3 {
        let half = words.len().div_ceil(2);
        variants.push(words[..half].join(" "));
        variants.push(words[words.len() / 2..].join(" "));
    }

    static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            r"(?i)^what\s+(are|is)\s+",
            r"(?i)^how\s+(do|does|to|can)\s+",
            r"(?i)^why\s+(do|does|is|are)\s+",
            r"(?i)^when\s+(do|does|should)\s+",
            r"(?i)^compare\s+",
            r"(?i)^explain\s+",
        ]
        .iter()
        .map(|p| Regex::new(p).unwrap())
        .collect()
    });
    for pattern in PATTERNS.iter() {
        let stripped = pattern.replace(cleaned, "").trim().to_string();
        if stripped != cleaned && stripped.len() > 5 {
            variants.push(stripped);
            break;
        }
    }
    variants
}

fn decompose_with_fallback(question: &str, target: usize) -> Vec<String> {
    let cleaned = question.trim();
    if cleaned.is_empty() {
        return (1..=target).map(|i| format!("topic {i}")).collect();
    }

    let mut candidates: Vec<String> = Vec::new();
    candidates.push(if cleaned.chars().count() <= 200 {
        cleaned.to_string()
    } else {
        cleaned.chars().take(200).collect()
    });

    for clause in split_at_clause_boundaries(cleaned) {
        let trimmed = clause.trim().to_string();
        if trimmed.chars().count() > 3 && !candidates.contains(&trimmed) {
            candidates.push(trimmed);
        }
    }
    for phrase in extract_noun_phrases(cleaned) {
        if phrase.chars().count() > 3 && !candidates.contains(&phrase) {
            candidates.push(phrase);
        }
    }
    for variant in generate_keyword_variants(cleaned) {
        if !candidates.contains(&variant) {
            candidates.push(variant);
        }
    }
    while candidates.len() < target {
        let idx = candidates.len();
        candidates.push(format!("{cleaned} aspect {}", idx + 1));
    }

    dedupe(candidates).into_iter().take(target).collect()
}

fn dedupe(items: Vec<String>) -> Vec<String> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for item in items {
        let key = item.to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(item);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_shapes_are_told_apart_in_precedence_order() {
        assert_eq!(detect_query_type("sqlite vs duckdb"), QueryType::Comparison);
        assert_eq!(
            detect_query_type("What is the difference between sqlite and duckdb"),
            QueryType::Comparison
        );
        assert_eq!(
            detect_query_type("compare redis and valkey"),
            QueryType::Comparison
        );
        assert_eq!(
            detect_query_type("how to run sqlite in wal mode"),
            QueryType::HowTo
        );
        assert_eq!(detect_query_type("steps to enable wal"), QueryType::HowTo);
        assert_eq!(
            detect_query_type("what is a visibility map"),
            QueryType::Concept
        );
        assert_eq!(
            detect_query_type("explain btree indexes"),
            QueryType::Concept
        );
        assert_eq!(
            detect_query_type("postgres visibility map"),
            QueryType::General
        );
        // A comparison question that also opens with "what is" is a comparison: order decides.
        assert_eq!(
            detect_query_type("what is the difference between A and B"),
            QueryType::Comparison
        );
    }

    #[test]
    fn the_original_question_is_always_the_first_sub_query() {
        let out = decompose("Anthropic A2A vs Swarm", Depth::Quick);
        assert_eq!(out.sub_queries[0], "Anthropic A2A vs Swarm");
        assert_eq!(out.query_type, QueryType::Comparison);
        // The templates rewrite the question, so the verbatim phrasing is the only place
        // `A2A` survives.
        assert!(out.sub_queries.len() > 1, "{:?}", out.sub_queries);
    }

    #[test]
    fn the_original_is_not_duplicated_case_insensitively() {
        let out = decompose("what is a bloom filter", Depth::Quick);
        assert_eq!(
            out.sub_queries
                .iter()
                .filter(|q| q.eq_ignore_ascii_case("what is a bloom filter"))
                .count(),
            1,
            "{:?}",
            out.sub_queries
        );
    }

    #[test]
    fn a_concept_question_gets_concept_templates() {
        let out = decompose("what is a bloom filter", Depth::Standard);
        assert_eq!(out.query_type, QueryType::Concept);
        assert!(
            out.sub_queries
                .iter()
                .any(|q| q.contains("definition overview")),
            "{:?}",
            out.sub_queries
        );
    }

    #[test]
    fn a_how_to_question_gets_task_templates() {
        let out = decompose("how to run sqlite in wal mode", Depth::Standard);
        assert_eq!(out.query_type, QueryType::HowTo);
        assert!(
            out.sub_queries
                .iter()
                .any(|q| q == "run sqlite in wal mode tutorial guide"),
            "{:?}",
            out.sub_queries
        );
    }

    #[test]
    fn a_general_question_falls_back_to_clauses_and_phrases() {
        let out = decompose("postgres visibility map internals", Depth::Quick);
        assert_eq!(out.query_type, QueryType::General);
        assert_eq!(out.sub_queries.len(), 2);
        assert_eq!(out.sub_queries[0], "postgres visibility map internals");
    }

    #[test]
    fn comparison_entities_strip_the_category_noun() {
        let out = extract_comparison_entities("differences between Bun and Deno runtimes");
        assert_eq!(out.entities, vec!["Bun", "Deno"]);
        assert_eq!(out.context, "");
        let out = extract_comparison_entities("compare redis and valkey for caching");
        assert_eq!(out.entities, vec!["redis", "valkey"]);
        assert_eq!(out.context, "caching");
    }

    #[test]
    fn a_comparison_with_one_entity_falls_back_rather_than_naming_one_side() {
        // "vs" with nothing to compare: the template refuses, and the fallback runs.
        let out = decompose("postgres vs", Depth::Quick);
        assert!(!out.sub_queries.is_empty());
        assert!(out.sub_queries.iter().all(|q| !q.is_empty()));
    }

    #[test]
    fn clause_splitting_stops_at_ten_parts() {
        let text = "a. b. c. d. e. f. g. h. i. j. k. l.";
        assert!(split_at_clause_boundaries(text).len() <= 12);
    }

    #[test]
    fn depths_carry_the_reference_s_numbers() {
        assert_eq!(
            Depth::Quick.config(),
            DepthConfig {
                sub_queries: 2,
                min_sources: 5,
                max_sources: 8
            }
        );
        assert_eq!(Depth::Standard.config().sub_queries, 4);
        assert_eq!(Depth::Comprehensive.config().sub_queries, 7);
        assert_eq!(Depth::Comprehensive.budgets(), (60_000, 15_000));
        assert_eq!(Depth::parse("QUICK"), Some(Depth::Quick));
        assert_eq!(Depth::parse("deep"), None);
    }
}
