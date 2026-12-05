//! The structured brief: what a keyless research call hands back instead of an LLM essay.
//!
//! Transcribed from the reference's `research/brief.ts`, `research/entity-extractor.ts` and
//! `search/highlights.ts`. A brief is not a summary — it is the *evidence*, shaped so a host
//! model can write the report without re-reading raw markdown: topics, quoted highlights, one
//! finding per source with its provenance, phrases two or more sources agree on, the gaps
//! nobody covered, and for comparison questions the sentences that actually compare.
//!
//! # Two things worth knowing before reading the code
//!
//! * **Boilerplate is the enemy.** A photo credit, an author byline, a navigation chain and a
//!   "press enter or click to view image in full size" caption all live in paragraphs that look
//!   like prose to a length heuristic. Every one of them is filtered here, because a fabricated
//!   finding is worse than a missing one.
//! * **Indices are 0-based into the full `sources` array**, and the brief's own work happens on
//!   the *fetched* subset. The reference remaps once, at the end, so a leading unfetched row
//!   cannot shift a citation by one. That remap is reproduced here — except for highlights, which
//!   the reference does not remap (they are 1-based into the fetched view). That is a defect in
//!   the reference and it is reproduced deliberately: a citation that is off by one is a
//!   citation that lies, so it is asserted in a test rather than quietly fixed.

use std::sync::LazyLock;

use regex::Regex;

use crate::decompose::QueryType;

/// How many highlights a brief carries.
pub const MAX_HIGHLIGHTS: usize = 12;
const MAX_KEY_FINDING_LEN: usize = 280;
const MAX_TOPICS: usize = 8;
const MAX_CROSS_REFS: usize = 10;
const MIN_PHRASE_LEN: usize = 4;
const MAX_TRADEOFFS: usize = 8;
const MAX_TRADEOFF_LEN: usize = 280;
const MAX_PASSAGE_LENGTH: usize = 500;
const MIN_PASSAGE_LENGTH: usize = 50;

/// One source as the pipeline knows it, after fetching.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub url: String,
    pub title: String,
    pub markdown: String,
    pub relevance_score: f64,
    pub fetched: bool,
    pub fetch_error: Option<String>,
    /// A `shell` capture is a page whose frame arrived before its content.
    pub content_level: Option<String>,
}

/// A quoted passage with the source it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    pub text: String,
    /// 1-based index into the **fetched** view — see the module note.
    pub source_index: usize,
    pub relevance_score: f64,
    pub source_url: String,
    pub source_title: String,
    pub section_heading: Option<String>,
    pub span_start: usize,
    pub span_end: usize,
}

/// Degrees of agreement between sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    High,
    Medium,
}

impl Confidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
        }
    }
}

/// A phrase two or more sources use.
#[derive(Debug, Clone, PartialEq)]
pub struct CrossReference {
    pub finding: String,
    /// 0-based indices into the **full** sources array.
    pub source_indices: Vec<usize>,
    pub confidence: Confidence,
}

/// One sentence a source uses that compares the things being compared.
#[derive(Debug, Clone, PartialEq)]
pub struct Tradeoff {
    pub text: String,
    /// 0-based index into the full sources array.
    pub source_index: usize,
    pub term: String,
}

/// The comparison section, only for comparison questions.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub entities: Vec<String>,
    pub comparison_points: Vec<String>,
    pub tradeoffs: Vec<Tradeoff>,
}

/// A gap the sources leave. Either a country-sized hole ("limited coverage for…") or a named
/// entity no sub-query was planned for.
#[derive(Debug, Clone, PartialEq)]
pub enum Gap {
    Uncovered(String),
    Entity { entity: String, reason: String },
}

impl Gap {
    pub fn as_text(&self) -> String {
        match self {
            Self::Uncovered(text) => text.clone(),
            Self::Entity { entity, reason } => format!("{entity} — {reason}"),
        }
    }
}

/// The brief.
#[derive(Debug, Clone, PartialEq)]
pub struct Brief {
    pub topics: Vec<String>,
    pub highlights: Vec<Highlight>,
    pub key_findings: Vec<String>,
    pub key_finding_sources: Vec<usize>,
    pub per_source_char_cap: usize,
    pub total_sources_char_cap: usize,
    pub cross_references: Vec<CrossReference>,
    pub comparison: Option<Comparison>,
    pub gaps: Vec<Gap>,
    pub query_type: QueryType,
}

/// Everything the brief needs from the world.
pub struct BriefInput<'a> {
    pub question: &'a str,
    pub sources: &'a [Source],
    pub sub_queries: &'a [String],
    pub per_source_char_cap: usize,
    pub total_sources_char_cap: usize,
    pub query_type: QueryType,
    pub comparison_entities: &'a [String],
}

/// Build the brief.
pub fn build(input: &BriefInput<'_>) -> Brief {
    let fetched: Vec<&Source> = input
        .sources
        .iter()
        .filter(|s| s.fetched && !s.markdown.is_empty())
        .collect();

    // Where each fetched row sits in the full array. Computed once; every index below is
    // expressed in the fetched view until it is mapped back through this.
    let fetched_to_full: Vec<usize> = fetched
        .iter()
        .map(|s| {
            input
                .sources
                .iter()
                .position(|candidate| std::ptr::eq(candidate, *s) || candidate == *s)
                .unwrap_or(0)
        })
        .collect();

    let highlights = extract_highlights(input.question, &fetched, MAX_HIGHLIGHTS);

    let topics = build_topics(input.sub_queries, &fetched);
    let findings = build_key_findings(&fetched);
    let key_findings: Vec<String> = findings.iter().map(|(text, _)| text.clone()).collect();
    let key_finding_sources: Vec<usize> = findings
        .iter()
        .map(|(_, idx)| *fetched_to_full.get(*idx).unwrap_or(&0))
        .collect();

    let cross_references = detect_cross_references(&fetched)
        .into_iter()
        .map(|mut reference| {
            reference.source_indices = reference
                .source_indices
                .iter()
                .filter_map(|idx| fetched_to_full.get(*idx).copied())
                .collect();
            reference
        })
        .collect();

    let mut gaps: Vec<Gap> = detect_gaps(input.sub_queries, &fetched)
        .into_iter()
        .map(Gap::Uncovered)
        .collect();
    gaps.extend(detect_entity_gaps(input.question, input.sub_queries));

    let comparison =
        if input.query_type == QueryType::Comparison && input.comparison_entities.len() >= 2 {
            Some(build_comparison(
                input.comparison_entities,
                &fetched,
                &fetched_to_full,
            ))
        } else {
            None
        };

    Brief {
        topics,
        highlights,
        key_findings,
        key_finding_sources,
        per_source_char_cap: input.per_source_char_cap,
        total_sources_char_cap: input.total_sources_char_cap,
        cross_references,
        comparison,
        gaps,
        query_type: input.query_type,
    }
}

/// Topic labels: the planner's sub-queries when there are any, else trimmed source titles.
fn build_topics(sub_queries: &[String], sources: &[&Source]) -> Vec<String> {
    if !sub_queries.is_empty() {
        return dedupe(sub_queries.iter().cloned())
            .into_iter()
            .take(MAX_TOPICS)
            .collect();
    }
    let labels: Vec<String> = sources
        .iter()
        .map(|s| {
            s.title
                .split(['–', '|', ':', '·', '-'])
                .next()
                .unwrap_or_default()
                .trim()
                .to_string()
        })
        .filter(|t| (5..=100).contains(&t.chars().count()))
        .collect();
    dedupe(labels).into_iter().take(MAX_TOPICS).collect()
}

/// One finding per source — its first substantive paragraph — ordered by relevance.
///
/// A source the reranker scored below zero produces nothing at all, and because the list is
/// sorted descending the scan can stop at the first one.
fn build_key_findings(sources: &[&Source]) -> Vec<(String, usize)> {
    let mut ordered: Vec<(usize, &&Source)> = sources.iter().enumerate().collect();
    ordered.sort_by(|a, b| {
        b.1.relevance_score
            .partial_cmp(&a.1.relevance_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut out: Vec<(String, usize)> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (fetched_idx, source) in ordered {
        if source.relevance_score < 0.0 {
            break;
        }
        let Some(first) = first_substantive_paragraph(&source.markdown) else {
            continue;
        };
        let trimmed = if first.chars().count() > MAX_KEY_FINDING_LEN {
            let head: String = first.chars().take(MAX_KEY_FINDING_LEN - 1).collect();
            format!("{}…", head.trim_end())
        } else {
            first
        };
        let key = trimmed.to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push((trimmed, fetched_idx));
    }
    out
}

static IMAGE_LEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*!?\[?!\[").unwrap());

static PHOTO_CREDITS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?i)\((?:AP Photo|Getty|Reuters|AFP|Bloomberg|EPA|Shutterstock)[^)]*\)",
        r"\bphoto by [A-Z]",
        r"(?i)^(?:photo|image|credit|caption)\s*:",
    ]
    .iter()
    .map(|p| Regex::new(p).unwrap())
    .collect()
});

static BYLINE_LEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^By\s+[A-Z][a-z]+(?:\s+[A-Z][a-z.]+){0,3}\b").unwrap());
static BYLINE_CHROME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b\d+\s+min read\b|\b(?:Published|Updated)\b|[|·]").unwrap());
static BYLINE_SOCIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:Share(?: on)?|Follow|Tweet|Email the author|Contact the author|Facebook|Twitter|LinkedIn|WhatsApp|Reddit|Print this)\b",
    )
    .unwrap()
});
static TERMINAL_PUNCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.!?](?:\s|$)").unwrap());

/// A nav chain is short labels joined by separators, with no sentence punctuation.
fn is_navigation_chain(text: &str) -> bool {
    let separators = text
        .chars()
        .filter(|c| matches!(c, '|' | '»' | '›' | '>' | '·'))
        .count();
    if separators < 3 {
        return false;
    }
    if TERMINAL_PUNCT.is_match(text) {
        return false;
    }
    let segments: Vec<&str> = text
        .split(['|', '»', '›', '>', '·'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if segments.len() < 4 {
        return false;
    }
    segments
        .iter()
        .all(|segment| segment.split_whitespace().count() <= 4)
}

/// Is this paragraph chrome rather than prose?
///
/// Checked against both the raw paragraph (a truncated image span never link-flattens) and the
/// flattened prose (a nav chain reads as plain text once its links are gone).
pub fn is_boilerplate(raw: &str, normalized: &str) -> bool {
    if IMAGE_LEAD.is_match(raw) {
        return true;
    }
    if PHOTO_CREDITS.iter().any(|re| re.is_match(normalized)) {
        return true;
    }
    if BYLINE_LEAD.is_match(normalized) {
        if BYLINE_CHROME.is_match(normalized) {
            return true;
        }
        // An author strip with share/follow labels and no terminal punctuation. A real sentence
        // that merely opens with "By <Name>" ends in a period, which is what keeps it.
        if BYLINE_SOCIAL.is_match(normalized) && !TERMINAL_PUNCT.is_match(normalized) {
            return true;
        }
    }
    is_navigation_chain(normalized)
}

/// The first paragraph long enough to be prose and not chrome.
pub fn first_substantive_paragraph(markdown: &str) -> Option<String> {
    for paragraph in markdown.split("\n\n") {
        let trimmed = paragraph.trim();
        if trimmed.chars().count() < 80 {
            continue;
        }
        if trimmed.starts_with('#') || trimmed.starts_with('|') || trimmed.starts_with("```") {
            continue;
        }
        let cleaned = strip_markdown_links(trimmed);
        if cleaned.chars().count() < 80 {
            continue;
        }
        let normalized = collapse_whitespace(&cleaned);
        if is_boilerplate(trimmed, &normalized) {
            continue;
        }
        return Some(normalized);
    }
    None
}

static IMAGE_CAPTION_CHROME: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?i)press enter or click to view image in full size",
        r"(?i)click to view image(?: in full size)?",
        r"(?i)view image in full size",
    ]
    .iter()
    .map(|p| Regex::new(p).unwrap())
    .collect()
});

static MD_IMAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[[^\]]*\]\([^)]*\)").unwrap());
static MD_IMAGE_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[!\[[^\]]*\]\([^)]*\)\]\([^)]*\)").unwrap());
static MD_INLINE_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\([^)]*\)").unwrap());
static MD_ORPHAN_CLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]\([^)]*\)").unwrap());
static MD_REFERENCE_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\[[^\]]*\]").unwrap());
static HTML_ANCHOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<a\b[^>]*>([\s\S]*?)</a>").unwrap());
static AUTOLINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<https?://[^>]+>").unwrap());
static BARE_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://\S+").unwrap());
static MULTISPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s{2,}").unwrap());

/// Flatten links, images and anchors to their labels.
///
/// Order matters: the inline-link rule runs before the orphan-close rule, so a well-formed link is
/// flattened to its label and only genuinely truncated halves (`](/@user?source=…`) are dropped.
pub fn strip_markdown_links(text: &str) -> String {
    let out = MD_IMAGE.replace_all(text, "");
    let out = MD_IMAGE_LINK.replace_all(&out, "");
    let out = MD_INLINE_LINK.replace_all(&out, "$1");
    let out = MD_ORPHAN_CLOSE.replace_all(&out, "");
    let out = MD_REFERENCE_LINK.replace_all(&out, "$1");
    let out = HTML_ANCHOR.replace_all(&out, "$1");
    let out = AUTOLINK.replace_all(&out, "");
    let out = BARE_URL.replace_all(&out, "");
    MULTISPACE.replace_all(&out, " ").trim().to_string()
}

/// Flatten links, then drop the image-viewer captions that survive as plain text.
pub fn strip_research_chrome(text: &str) -> String {
    let mut out = strip_markdown_links(text);
    for pattern in IMAGE_CAPTION_CHROME.iter() {
        out = pattern.replace_all(&out, " ").to_string();
    }
    MULTISPACE.replace_all(&out, " ").trim().to_string()
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Phrases three consecutive words long that two or more sources use.
///
/// Chrome is stripped first, or shared boilerplate (avatar URLs, "view image in full size")
/// masquerades as agreement.
pub fn detect_cross_references(sources: &[&Source]) -> Vec<CrossReference> {
    if sources.len() < 2 {
        return Vec::new();
    }

    let mut phrases: Vec<(String, Vec<usize>)> = Vec::new();
    for (idx, source) in sources.iter().enumerate() {
        let content = strip_research_chrome(&source.markdown).to_lowercase();
        let words: Vec<&str> = content
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= MIN_PHRASE_LEN && !CROSS_STOP_WORDS.contains(w))
            .collect();

        let mut seen_here: Vec<String> = Vec::new();
        for window in words.windows(3) {
            let phrase = window.join(" ");
            if seen_here.contains(&phrase) {
                continue;
            }
            seen_here.push(phrase.clone());
            match phrases.iter_mut().find(|(p, _)| *p == phrase) {
                Some((_, indices)) => {
                    if !indices.contains(&idx) {
                        indices.push(idx);
                    }
                }
                None => phrases.push((phrase, vec![idx])),
            }
        }
    }

    let mut candidates: Vec<CrossReference> = phrases
        .into_iter()
        .filter(|(_, indices)| indices.len() >= 2)
        .map(|(phrase, mut indices)| {
            indices.sort_unstable();
            CrossReference {
                finding: phrase,
                confidence: if indices.len() >= 3 {
                    Confidence::High
                } else {
                    Confidence::Medium
                },
                source_indices: indices,
            }
        })
        .collect();

    candidates.sort_by_key(|reference| std::cmp::Reverse(reference.source_indices.len()));
    dedupe_overlapping(candidates)
        .into_iter()
        .take(MAX_CROSS_REFS)
        .collect()
}

/// Drop a phrase whose words are already covered by a better-ranked one.
fn dedupe_overlapping(references: Vec<CrossReference>) -> Vec<CrossReference> {
    let mut kept: Vec<CrossReference> = Vec::new();
    let mut used: Vec<String> = Vec::new();
    for reference in references {
        let words: Vec<&str> = reference.finding.split(' ').collect();
        let overlap = words
            .iter()
            .filter(|w| used.contains(&w.to_string()))
            .count();
        if !kept.is_empty() && overlap >= words.len().saturating_sub(1) {
            continue;
        }
        for word in &words {
            used.push(word.to_string());
        }
        kept.push(reference);
    }
    kept
}

/// Sub-queries whose significant words the sources barely mention.
fn detect_gaps(sub_queries: &[String], sources: &[&Source]) -> Vec<String> {
    if sub_queries.is_empty() {
        return Vec::new();
    }
    let content = sources
        .iter()
        .map(|s| s.markdown.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");

    let mut gaps = Vec::new();
    for query in sub_queries {
        let words: Vec<String> = query
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= MIN_PHRASE_LEN && !CROSS_STOP_WORDS.contains(w))
            .map(str::to_string)
            .collect();
        if words.is_empty() {
            continue;
        }
        let found = words
            .iter()
            .filter(|w| content.contains(w.as_str()))
            .count();
        if (found as f64) / (words.len() as f64) < 0.5 {
            gaps.push(format!("Limited coverage for: \"{query}\""));
        }
    }
    gaps
}

/// Named things the question asks about that no sub-query was planned for.
///
/// Only four shapes count as a "named entity": an ALL-CAPS acronym, a CamelCase word, a
/// mixed-case identifier with digits (`A2A`, `PG18`, `S3`), or a double-quoted phrase. That
/// narrowness is the point — a false positive here is a gap report about a word nobody cared
/// about.
pub fn detect_entity_gaps(question: &str, sub_queries: &[String]) -> Vec<Gap> {
    let entities = extract_named_entities(question);
    if entities.is_empty() {
        return Vec::new();
    }
    let haystack = sub_queries.join(" \n ").to_lowercase();
    entities
        .into_iter()
        .filter(|entity| !haystack.contains(&entity.to_lowercase()))
        .map(|entity| Gap::Entity {
            entity,
            reason: "no sub-query planned".to_string(),
        })
        .collect()
}

static QUOTED_PHRASE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"["“]([^"”]{2,80})["”]"#).unwrap());
static ENTITY_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[A-Z][A-Za-z0-9]+|[A-Z][A-Z0-9]+)$").unwrap());

pub fn extract_named_entities(input: &str) -> Vec<String> {
    if input.is_empty() {
        return Vec::new();
    }
    let mut seen: Vec<(String, String)> = Vec::new();

    for caps in QUOTED_PHRASE.captures_iter(input) {
        let phrase = caps.get(1).map(|m| m.as_str()).unwrap_or_default().trim();
        if phrase.is_empty() {
            continue;
        }
        let key = phrase.to_lowercase();
        if !seen.iter().any(|(k, _)| *k == key) {
            seen.push((key, phrase.to_string()));
        }
    }

    for raw in input.split(|c: char| c.is_whitespace() || ",;:.!?()[]{}".contains(c) || c == '-') {
        let token: String = raw.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
        if token.is_empty() {
            continue;
        }
        if ENTITY_STOP_WORDS.contains(&token.to_lowercase().as_str()) {
            continue;
        }
        if !ENTITY_TOKEN.is_match(&token) {
            continue;
        }
        let key = token.to_lowercase();
        if !seen.iter().any(|(k, _)| *k == key) {
            seen.push((key, token));
        }
    }

    seen.into_iter().map(|(_, entity)| entity).collect()
}

const COMPARISON_TERMS: &[&str] = &[
    "faster",
    "slower",
    "better",
    "worse",
    "more",
    "less",
    "easier",
    "harder",
    "simpler",
    "complex",
    "lightweight",
    "heavy",
    "performance",
    "scalability",
    "ecosystem",
    "community",
    "support",
];

/// Sentences that pair a compared entity with a comparison term.
///
/// The co-location is what makes the keyword a signal worth quoting: "faster" in a sentence that
/// never names either side says nothing about the comparison.
fn build_comparison(
    entities: &[String],
    sources: &[&Source],
    fetched_to_full: &[usize],
) -> Comparison {
    let mut points: Vec<String> = Vec::new();
    let mut tradeoffs: Vec<Tradeoff> = Vec::new();
    let mut seen_sentences: Vec<String> = Vec::new();
    let entities_lower: Vec<String> = entities.iter().map(|e| e.to_lowercase()).collect();

    let matchers: Vec<(String, Regex)> = COMPARISON_TERMS
        .iter()
        .map(|term| {
            (
                (*term).to_string(),
                Regex::new(&format!(r"\b{term}\b")).unwrap(),
            )
        })
        .collect();

    for (idx, source) in sources.iter().enumerate() {
        let cleaned = strip_markdown_links(&source.markdown);
        for sentence in split_sentences(&cleaned) {
            let lower = sentence.to_lowercase();
            if !entities_lower.iter().any(|e| lower.contains(e)) {
                continue;
            }
            let matched: Vec<String> = matchers
                .iter()
                .filter(|(_, re)| re.is_match(&lower))
                .map(|(term, _)| term.clone())
                .collect();
            if matched.is_empty() {
                continue;
            }
            for term in &matched {
                if !points.contains(term) {
                    points.push(term.clone());
                }
            }

            let dedupe_key: String = lower.chars().take(120).collect();
            if seen_sentences.contains(&dedupe_key) {
                continue;
            }
            seen_sentences.push(dedupe_key);

            if tradeoffs.len() < MAX_TRADEOFFS {
                let text = if sentence.chars().count() > MAX_TRADEOFF_LEN {
                    let head: String = sentence.chars().take(MAX_TRADEOFF_LEN - 1).collect();
                    format!("{}…", head.trim_end())
                } else {
                    sentence.clone()
                };
                tradeoffs.push(Tradeoff {
                    text,
                    source_index: fetched_to_full.get(idx).copied().unwrap_or(idx),
                    term: matched[0].clone(),
                });
            }
        }
    }

    Comparison {
        entities: entities.to_vec(),
        comparison_points: points,
        tradeoffs,
    }
}

/// Split prose on terminal punctuation, keeping units of at least 20 characters.
fn split_sentences(text: &str) -> Vec<String> {
    let collapsed = collapse_whitespace(text);
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in collapsed.chars() {
        current.push(ch);
        if matches!(ch, '.' | '!' | '?') {
            let trimmed = current.trim().to_string();
            if trimmed.chars().count() >= 20 {
                out.push(trimmed);
            }
            current.clear();
        }
    }
    let trimmed = current.trim().to_string();
    if trimmed.chars().count() >= 20 {
        out.push(trimmed);
    }
    out
}

/// A passage of a source, with the offsets it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    pub text: String,
    pub char_start: usize,
    pub char_end: usize,
}

fn should_keep_passage(trimmed: &str) -> bool {
    if trimmed.chars().count() < MIN_PASSAGE_LENGTH {
        return false;
    }
    if trimmed.starts_with('#') || trimmed.starts_with('|') || trimmed.starts_with("```") {
        return false;
    }
    if trimmed.starts_with("- ") && trimmed.chars().count() <= 120 {
        return false;
    }
    true
}

/// Split a markdown body into paragraphs that could be a highlight, keeping char offsets so a
/// highlight can point back at the original text.
pub fn split_into_passages(markdown: &str) -> Vec<Passage> {
    if markdown.is_empty() {
        return Vec::new();
    }
    let bytes = markdown.as_bytes();
    let mut out = Vec::new();
    let mut block_start = 0usize;

    let mut consider = |raw_start: usize, raw_end: usize| {
        if raw_end <= raw_start {
            return;
        }
        let raw = &markdown[raw_start..raw_end];
        let leading = raw.len() - raw.trim_start().len();
        let trailing_len = raw.trim_end().len();
        if trailing_len <= leading {
            return;
        }
        let start = raw_start + leading;
        let end = raw_start + trailing_len;
        let trimmed = &markdown[start..end];
        if !should_keep_passage(trimmed) {
            return;
        }
        let text: String = trimmed.chars().take(MAX_PASSAGE_LENGTH).collect();
        out.push(Passage {
            char_end: start + text.len(),
            text,
            char_start: start,
        });
    };

    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut j = i;
            while j < bytes.len() && bytes[j] == b'\n' {
                j += 1;
            }
            if j - i >= 2 {
                consider(block_start, i);
                block_start = j;
            }
            i = j;
            continue;
        }
        i += 1;
    }
    consider(block_start, markdown.len());
    out
}

/// The nearest preceding heading for a passage, or `None` before the first one.
fn heading_for(markdown: &str, char_start: usize) -> Option<String> {
    let mut nearest: Option<String> = None;
    let mut offset = 0usize;
    for line in markdown.split_inclusive('\n') {
        if offset > char_start {
            break;
        }
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix('#') {
            let text = rest.trim_start_matches('#').trim().to_string();
            if !text.is_empty() {
                nearest = Some(text);
            }
        }
        offset += line.len();
    }
    nearest
}

/// Highlights: the best passages across all fetched sources.
///
/// The reference prefers a cross-encoder and falls back to each source's first passage. There is
/// no reranker here, so the fallback is the whole path — and it is the reference's own fallback,
/// not an approximation of it.
pub fn extract_highlights(question: &str, sources: &[&Source], max: usize) -> Vec<Highlight> {
    let _ = question;
    let mut out = Vec::new();
    for (idx, source) in sources.iter().enumerate() {
        if out.len() >= max {
            break;
        }
        let passages = split_into_passages(&source.markdown);
        if let Some(first) = passages.first() {
            let text: String = first.text.chars().take(MAX_PASSAGE_LENGTH).collect();
            out.push(Highlight {
                source_index: idx + 1,
                relevance_score: source.relevance_score,
                source_url: source.url.clone(),
                source_title: source.title.clone(),
                section_heading: heading_for(&source.markdown, first.char_start),
                span_start: first.char_start,
                span_end: first.char_start + text.len(),
                text,
            });
            continue;
        }
        let snippet = collapse_whitespace(&source.markdown);
        if snippet.is_empty() {
            continue;
        }
        let text: String = snippet.chars().take(MAX_PASSAGE_LENGTH).collect();
        out.push(Highlight {
            source_index: idx + 1,
            relevance_score: source.relevance_score,
            source_url: source.url.clone(),
            source_title: source.title.clone(),
            section_heading: None,
            span_start: 0,
            span_end: text.len(),
            text,
        });
    }
    out
}

fn dedupe(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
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

const ENTITY_STOP_WORDS: &[&str] = &[
    "what",
    "how",
    "why",
    "when",
    "where",
    "which",
    "who",
    "whose",
    "is",
    "are",
    "was",
    "were",
    "be",
    "been",
    "being",
    "the",
    "a",
    "an",
    "and",
    "or",
    "but",
    "so",
    "in",
    "on",
    "of",
    "for",
    "to",
    "by",
    "as",
    "at",
    "from",
    "with",
    "about",
    "do",
    "does",
    "did",
    "can",
    "could",
    "should",
    "would",
    "will",
    "shall",
    "may",
    "might",
    "best",
    "top",
    "good",
    "better",
    "worst",
    "between",
    "among",
    "across",
    "tradeoffs",
    "tradeoff",
    "comparison",
    "overview",
    "guide",
    "tutorial",
];

const CROSS_STOP_WORDS: &[&str] = &[
    "about", "after", "also", "been", "before", "being", "between", "both", "could", "does",
    "doing", "done", "each", "even", "every", "from", "have", "here", "into", "just", "like",
    "made", "make", "many", "more", "most", "much", "must", "need", "only", "other", "over",
    "same", "should", "some", "such", "than", "that", "their", "them", "then", "there", "these",
    "they", "this", "those", "through", "very", "want", "well", "were", "what", "when", "where",
    "which", "while", "will", "with", "would", "your",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn source(url: &str, title: &str, markdown: &str, score: f64) -> Source {
        Source {
            url: url.to_string(),
            title: title.to_string(),
            markdown: markdown.to_string(),
            relevance_score: score,
            fetched: true,
            fetch_error: None,
            content_level: None,
        }
    }

    #[test]
    fn a_link_is_flattened_to_its_label_and_a_broken_half_is_dropped() {
        let out = strip_markdown_links(
            "See [the docs](https://example.com/x) and ![an image](https://example.com/i.png) \
             and the orphan]( ?source=postpage--abc).",
        );
        assert!(out.contains("the docs"), "{out}");
        assert!(!out.contains("https://example.com/x"), "{out}");
        assert!(!out.contains("an image"), "{out}");
        assert!(
            !out.contains("?source="),
            "a truncated link half must not survive: {out}"
        );
    }

    #[test]
    fn a_photo_credit_is_not_a_key_finding() {
        let markdown = format!(
            "A caption for the lead photograph of this piece (AP Photo/Jane Doe), long enough to \
             clear the eighty character bar that the paragraph rule sets.\n\n{}",
            "This is the actual article body, a real paragraph of prose that says something about \
             the subject at hand and runs long enough to be a finding."
        );
        let s = source("https://example.com/a", "A", &markdown, 0.5);
        let finding = first_substantive_paragraph(&s.markdown).unwrap();
        assert!(!finding.contains("AP Photo"), "{finding}");
        assert!(finding.contains("actual article body"), "{finding}");
    }

    #[test]
    fn a_byline_strip_is_not_a_key_finding_but_a_sentence_opening_with_by_is() {
        let byline = "By Jane Smith Share on Twitter Follow this reporter Email the author now";
        assert!(is_boilerplate(byline, byline));
        let prose = "By reducing the memory footprint this approach makes the whole pipeline practical on a single machine, which is the point.";
        assert!(!is_boilerplate(prose, prose));
        // The same lead WITH a byline marker is chrome.
        let marked = "By Jane Smith | 5 min read | Published yesterday in Engineering";
        assert!(is_boilerplate(marked, marked));
    }

    #[test]
    fn a_navigation_chain_is_not_prose() {
        let nav = "Home | News | Technology | Reviews | About us";
        assert!(is_navigation_chain(nav));
        assert!(!is_navigation_chain(
            "Home | News and this one is a real sentence that ends."
        ));
    }

    #[test]
    fn cross_references_need_two_sources() {
        let a = source(
            "https://a.example",
            "A",
            "logical replication slots hold wal segments until the subscriber confirms receipt",
            0.5,
        );
        let b = source(
            "https://b.example",
            "B",
            "logical replication slots hold wal segments and can fill a disk if the subscriber is gone",
            0.4,
        );
        let references = detect_cross_references(&[&a, &b]);
        assert!(!references.is_empty());
        assert!(references.iter().all(|r| r.source_indices.len() >= 2));
        assert_eq!(references[0].confidence, Confidence::Medium);
        // One source alone agrees with nobody.
        assert!(detect_cross_references(&[&a]).is_empty());
    }

    #[test]
    fn a_cross_reference_can_be_high_confidence_with_three_sources() {
        let text = "logical replication slots hold wal segments until confirmed";
        let a = source("https://a.example", "A", text, 0.5);
        let b = source("https://b.example", "B", text, 0.4);
        let c = source("https://c.example", "C", text, 0.3);
        let references = detect_cross_references(&[&a, &b, &c]);
        assert!(references.iter().any(|r| r.confidence == Confidence::High));
    }

    #[test]
    fn a_gap_is_reported_when_a_sub_query_is_barely_covered() {
        let s = source(
            "https://a.example",
            "A",
            "only sqlite is mentioned here at all",
            0.5,
        );
        let gaps = detect_gaps(&["sqlite wal mode checkpoint tuning".to_string()], &[&s]);
        assert_eq!(gaps.len(), 1);
        assert!(gaps[0].starts_with("Limited coverage for:"));
    }

    #[test]
    fn named_entities_are_acronyms_identifiers_and_quoted_phrases() {
        let entities = extract_named_entities("Anthropic A2A vs \"agent swarm\" for PG18");
        assert!(entities.iter().any(|e| e == "Anthropic"));
        assert!(entities.iter().any(|e| e == "A2A"));
        assert!(entities.iter().any(|e| e == "agent swarm"));
        // Ordinary words are not entities.
        assert!(!entities.iter().any(|e| e == "what"));
    }

    #[test]
    fn an_entity_no_sub_query_covers_is_a_gap() {
        let gaps = detect_entity_gaps(
            "Anthropic A2A vs Swarm",
            &["Anthropic vs Swarm".to_string()],
        );
        assert_eq!(
            gaps,
            vec![Gap::Entity {
                entity: "A2A".to_string(),
                reason: "no sub-query planned".to_string()
            }]
        );
    }

    #[test]
    fn a_tradeoff_must_share_a_sentence_with_an_entity() {
        let s = source(
            "https://example.com/a",
            "A",
            "SQLite is faster than DuckDB for small scans, which surprises people.\n\n\
             PostgreSQL is a database server and this sentence has no comparison term in it at all.",
            0.5,
        );
        let comparison = build_comparison(&["SQLite".into(), "DuckDB".into()], &[&s], &[0]);
        assert_eq!(comparison.tradeoffs.len(), 1);
        assert_eq!(comparison.tradeoffs[0].term, "faster");
        assert!(comparison.comparison_points.contains(&"faster".to_string()));
    }

    #[test]
    fn key_findings_are_ordered_by_relevance_and_deduplicated() {
        let body = "A paragraph that is long enough to count as substantive prose and says something about the topic at hand, which is what a finding needs.";
        let a = source("https://a.example", "A", body, 0.9);
        let b = source("https://b.example", "B", body, 0.5);
        let built = build(&BriefInput {
            question: "a question",
            sources: &[a, b],
            sub_queries: &[],
            per_source_char_cap: 3000,
            total_sources_char_cap: 40000,
            query_type: QueryType::General,
            comparison_entities: &[],
        });
        assert_eq!(
            built.key_findings.len(),
            1,
            "identical prose is one finding"
        );
        assert_eq!(built.key_finding_sources.len(), 1);
    }

    #[test]
    fn highlights_are_one_based_into_the_fetched_view() {
        // The reference does not remap these, and neither does this port: it is asserted so the
        // day someone "fixes" it, the test says what changed.
        let body = "A paragraph long enough to be a passage, describing what the page is about in \
                    some detail so that the length rule keeps it.\n\nSecond paragraph here.";
        let s = source("https://a.example", "A", body, 0.5);
        let highlights = extract_highlights("q", &[&s], 5);
        assert_eq!(highlights[0].source_index, 1);
        assert!(highlights[0].span_end > highlights[0].span_start);
    }

    #[test]
    fn an_unfetched_source_does_not_shift_a_finding_index() {
        let body = "A paragraph long enough to count as a substantive finding about the topic, \
                    with enough words to clear the eighty character bar that this module sets.";
        let mut unfetched = source("https://b.example", "B", "", 0.1);
        unfetched.fetched = false;
        let fetched = source("https://a.example", "A", body, 0.5);
        let built = build(&BriefInput {
            question: "q",
            sources: &[unfetched, fetched],
            sub_queries: &[],
            per_source_char_cap: 3000,
            total_sources_char_cap: 40000,
            query_type: QueryType::General,
            comparison_entities: &[],
        });
        assert_eq!(built.key_findings.len(), 1);
        // The finding came from sources[1]; the index must say so.
        assert_eq!(built.key_finding_sources, vec![1]);
    }

    #[test]
    fn topics_prefer_the_planned_sub_queries() {
        let body = "Prose that is long enough to be a finding, honest.";
        let s = source("https://a.example", "A title — with a dash", body, 0.5);
        let built = build(&BriefInput {
            question: "q",
            sources: &[s],
            sub_queries: &["one".to_string(), "two".to_string()],
            per_source_char_cap: 3000,
            total_sources_char_cap: 40000,
            query_type: QueryType::General,
            comparison_entities: &[],
        });
        assert_eq!(built.topics, vec!["one", "two"]);
    }
}
