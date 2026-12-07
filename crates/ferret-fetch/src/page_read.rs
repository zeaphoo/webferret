//! Reading the pages a search returned, and the evidence drawn from them.
//!
//! Reading is a *separate tier* from dispatch. `ferret-search` deliberately has no dependency on
//! this crate (see `crates/ferret-search/tests/dependency_graph.rs`): a fast-tier search cannot read
//! a page even by accident. This module is where a caller asks for that extra work, and it is the
//! only place that turns a result list into `evidence[]` and `citations[]`.
//!
//! `docs/spec/search-read.md` is the written form. Three rules shape it:
//!
//! 1. **A failed page is marked, never replaced.** With `read: N`, a lower-ranked result does not
//!    take the failed page's place: the caller asked for the top N, and a substitute would hide
//!    which sources were actually consulted.
//! 2. **Evidence is quoted, not paraphrased.** Every excerpt carries the character-exact range it
//!    was cut from, so a caller can verify the quote against the page it names.
//! 3. **No reranker, and the response says so by construction.** Passages are chosen with a local
//!    lexical rule (an excerpt that contains query terms is preferred, the first substantive block
//!    otherwise). That is a deliberate divergence from the reference's first-paragraph fallback and
//!    is recorded in the spec.

use std::time::Instant;

use ferret_core::fetch::FetchOutput;
use ferret_core::search::{Citation, EvidenceItem, SearchOutput, SearchResultItem, SourceSpan};
use ferret_core::tokens::{apply_aggregate_markdown_budget, count_tokens, truncate_by_tokens};
use ferret_core::{ErrorCode, FetchFailedReason, SearchDepth};
use ferret_store::content::sha256_hex;

use crate::{FetchRequest, Fetcher};

/// How many result pages `read: N` accepts, at most.
pub const MAX_READ: usize = 3;

/// How many pages an implied read (deep tier, `include_full_markdown`) reads when the
/// caller sets no `max_fetches`.
pub const IMPLIED_READ: usize = 3;

/// A hard ceiling on one call's page reads, independent of `max_fetches`. Every read is a
/// network request; a caller asking for a hundred is asking for a crawl.
pub const MAX_FETCHES: usize = 20;

/// The default budget for evidence excerpts when the caller sets no `max_tokens_out`.
pub const DEFAULT_EVIDENCE_TOKENS: usize = 4000;

/// The longest excerpt one evidence item may carry.
const MAX_PASSAGE_CHARS: usize = 500;
/// Blocks shorter than this are navigation, labels or list items, not evidence.
const MIN_PASSAGE_CHARS: usize = 40;
/// At most this many evidence items across one search, however many pages were read.
const MAX_EVIDENCE_ITEMS: usize = 20;

/// What the caller asked for, translated into a reading plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadPlan {
    pub read: bool,
    /// Pages to read, counted from the top of the result list.
    pub limit: usize,
    /// True for `read: N` — the N named pages, no substitutions. False for an implied read.
    pub exact: bool,
}

impl ReadPlan {
    pub const fn none() -> Self {
        Self {
            read: false,
            limit: 0,
            exact: false,
        }
    }
}

/// Decide whether this call reads pages, and how many.
///
/// `read` wins over the tier when it is set, because it is the explicit request; `0` turns
/// reading off. Fast and ultra-fast tiers never read, even when pages could be useful, because
/// that is what the tier promises.
pub fn plan(
    depth: SearchDepth,
    read: Option<usize>,
    include_full_markdown: bool,
    max_fetches: Option<usize>,
) -> ReadPlan {
    if !depth.reads_pages() {
        return ReadPlan::none();
    }
    if let Some(n) = read {
        return if n == 0 {
            ReadPlan::none()
        } else {
            ReadPlan {
                read: true,
                limit: n.min(MAX_READ),
                exact: true,
            }
        };
    }
    if !include_full_markdown && depth != SearchDepth::Deep {
        return ReadPlan::none();
    }
    let limit = max_fetches.unwrap_or(IMPLIED_READ).min(MAX_FETCHES);
    if limit == 0 {
        return ReadPlan::none();
    }
    ReadPlan {
        read: true,
        limit,
        exact: false,
    }
}

/// Validate a caller-supplied `read` value.
pub fn validate_read(value: usize) -> Result<(), String> {
    if value <= MAX_READ {
        Ok(())
    } else {
        Err(format!(
            "read must be a whole number from 0 to {MAX_READ}; got {value}"
        ))
    }
}

/// Options for one enrichment pass.
#[derive(Debug, Clone, Copy)]
pub struct ReadOptions {
    pub plan: ReadPlan,
    pub include_full_markdown: bool,
    /// Budget for page text. Evidence and full markdown each spend it; the JSON envelope is
    /// not counted, exactly as `cache`'s budget covers bodies rather than keys.
    pub max_tokens_out: Option<usize>,
}

/// What the reading pass did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadStats {
    pub pages_read: usize,
    pub pages_failed: usize,
    pub elapsed_ms: u64,
}

/// Read the top of the result list and attach evidence, citations and (when asked) bodies.
///
/// A search whose results are empty, or a plan that reads nothing, is a no-op: `fetch_time_ms`
/// stays zero, which is the property a fast-tier search is tested for.
pub async fn enrich(
    output: &mut SearchOutput,
    fetcher: &Fetcher,
    query: &str,
    opts: &ReadOptions,
) -> ReadStats {
    if !opts.plan.read || output.results.is_empty() {
        return ReadStats::default();
    }
    let started = Instant::now();

    let targets: Vec<usize> = (0..output.results.len().min(opts.plan.limit)).collect();
    let fetched = futures_util::future::join_all(targets.iter().map(|&index| {
        let url = output.results[index].url.clone();
        async move {
            let outcome = fetcher
                .fetch(
                    &url,
                    &FetchRequest {
                        render: false,
                        force_refresh: false,
                        headers: Vec::new(),

                        ..FetchRequest::default()
                    },
                )
                .await;
            (index, outcome)
        }
    }))
    .await;

    let mut stats = ReadStats::default();
    let mut pages: Vec<ReadPage> = Vec::new();
    for (index, outcome) in fetched {
        match outcome.failure {
            Some(failure) => {
                stats.pages_failed += 1;
                let reason = failure_reason(failure.code);
                let item = &mut output.results[index];
                item.fetch_failed = Some(reason);
                // A timed-out page still has a usable snippet. Promoting it is honest as long
                // as the failure stays recorded; a hard failure gets no substitute text.
                if is_timeout(reason) && !item.snippet.trim().is_empty() {
                    item.markdown_content = Some(item.snippet.clone());
                    item.content_from_snippet = Some(true);
                }
            }
            None => {
                stats.pages_read += 1;
                let payload: FetchOutput = outcome.payload;
                let markdown = payload.markdown;
                pages.push(ReadPage {
                    index,
                    url: output.results[index].url.clone(),
                    title: output.results[index].title.clone(),
                    markdown: markdown.clone(),
                });
                if opts.include_full_markdown {
                    output.results[index].markdown_content = Some(markdown);
                }
            }
        }
    }

    let evidence = evidence_from_pages(query, &output.results, &pages, opts.max_tokens_out);
    if !evidence.is_empty() {
        let citations = build_citations(&output.results, &evidence);
        output.citations = Some(citations);
        output.evidence = Some(evidence);
    }

    if opts.include_full_markdown
        && let Some(max) = opts.max_tokens_out
    {
        apply_aggregate_markdown_budget(
            &mut output.results,
            |item| item.markdown_content.clone().unwrap_or_default(),
            |item, body| {
                item.markdown_content = (!body.is_empty()).then_some(body);
            },
            max,
        );
    }

    stats.elapsed_ms = started.elapsed().as_millis() as u64;
    output.fetch_time_ms = output.fetch_time_ms.saturating_add(stats.elapsed_ms);
    output.total_time_ms = output.total_time_ms.saturating_add(stats.elapsed_ms);
    output.response_time_ms = output.response_time_ms.saturating_add(stats.elapsed_ms);
    stats
}

/// One page that was read successfully.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadPage {
    /// The result's position, used to borrow its relevance score.
    pub index: usize,
    pub url: String,
    pub title: String,
    pub markdown: String,
}

/// Turn read pages into evidence items, best first and within `max_tokens`.
///
/// Pure: no clock, no network, no model. The reference ranks passages with a cross-encoder and
/// falls back to each page's first paragraph; this build has no reranker, so the passage is chosen
/// lexically (see [`best_passage`]) and the item's `score` is the result's own relevance score.
/// The divergence is recorded in `docs/spec/search-read.md`.
pub fn evidence_from_pages(
    query: &str,
    results: &[SearchResultItem],
    pages: &[ReadPage],
    max_tokens: Option<usize>,
) -> Vec<EvidenceItem> {
    let mut candidates: Vec<Candidate> = Vec::new();
    for page in pages {
        let Some(passage) = best_passage(&page.markdown, query, &page.url, &page.title) else {
            continue;
        };
        let score = results
            .get(page.index)
            .map(|item| item.relevance_score)
            .unwrap_or(0.0);
        candidates.push(Candidate {
            item: passage,
            score,
        });
    }
    // Best first; ties keep the higher-ranked result's passage because the sort is stable and
    // candidates were pushed in result order.
    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    candidates.truncate(MAX_EVIDENCE_ITEMS);

    let budget = max_tokens.unwrap_or(DEFAULT_EVIDENCE_TOKENS);
    let mut used = 0usize;
    let mut evidence = Vec::new();
    for candidate in candidates {
        let remaining = budget.saturating_sub(used);
        if remaining == 0 {
            break;
        }
        let excerpt = truncate_by_tokens(&candidate.item.text, remaining);
        if excerpt.trim().is_empty() || is_link_heavy(&excerpt) {
            continue;
        }
        used += count_tokens(&excerpt);
        evidence.push(EvidenceItem {
            citation_id: citation_id(&candidate.item.url, candidate.item.start),
            excerpt,
            score: candidate.score,
            section_heading: candidate.item.heading.clone(),
            source_span: SourceSpan {
                start: candidate.item.start,
                end: candidate.item.end,
            },
            title: candidate.item.title.clone(),
            url: candidate.item.url.clone(),
        });
    }
    evidence
}

/// One result's best passage, before budgeting.
struct Candidate {
    item: Passage,
    score: f64,
}

/// A block of prose cut from a page, with where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passage {
    pub text: String,
    /// Character offset of the excerpt's first character in the source markdown.
    pub start: u64,
    /// Character offset one past the excerpt's last character.
    pub end: u64,
    pub heading: Option<String>,
    pub url: String,
    pub title: String,
}

/// The best passage for `query` on one page.
///
/// Preference order: the first block that contains a query token, choosing the block with the
/// most distinct token hits; otherwise the first substantive block. The reference's keyless
/// fallback takes the first block unconditionally; this is the recorded divergence.
pub fn best_passage(markdown: &str, query: &str, url: &str, title: &str) -> Option<Passage> {
    let passages = split_passages(markdown);
    if passages.is_empty() {
        return None;
    }
    let tokens = query_tokens(query);
    let mut best: Option<(&Block, usize)> = None;
    for block in &passages {
        if tokens.is_empty() {
            break;
        }
        let hits = tokens
            .iter()
            .filter(|token| block.text.to_lowercase().contains(token.as_str()))
            .count();
        if hits > 0 {
            match best {
                Some((_, best_hits)) if hits <= best_hits => {}
                _ => best = Some((block, hits)),
            }
        }
    }
    let chosen = best.map(|(block, _)| block).unwrap_or(&passages[0]);
    Some(Passage {
        text: chosen.text.clone(),
        start: chosen.start,
        end: chosen.end,
        heading: chosen.heading.clone(),
        url: url.to_string(),
        title: title.to_string(),
    })
}

/// A substantive block of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub text: String,
    pub start: u64,
    pub end: u64,
    pub heading: Option<String>,
}

/// Cut markdown into substantive blocks, tracking character offsets and headings.
///
/// Blocks are separated by blank lines. Headings are not passages: they label the block that
/// follows. Table rows, fences, short list items and very short blocks are skipped for the same
/// reason they are skipped in the reference — they are chrome, not prose.
pub fn split_passages(markdown: &str) -> Vec<Block> {
    if markdown.trim().is_empty() {
        return Vec::new();
    }
    let mut blocks = Vec::new();
    let mut heading: Option<String> = None;
    let mut cursor = 0usize; // byte offset into markdown
    let mut char_cursor = 0usize; // character offset of `cursor`

    let mut flush = |raw: &str, raw_start_char: usize| {
        let leading_bytes = raw.len() - raw.trim_start().len();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let start_char = raw_start_char + char_len(&raw[..leading_bytes]);
        if !trimmed.contains('\n')
            && let Some(text) = trimmed.strip_prefix('#')
        {
            heading = Some(text.trim_start_matches('#').trim().to_string());
            return;
        }
        if trimmed.chars().count() < MIN_PASSAGE_CHARS
            || trimmed.starts_with('|')
            || trimmed.starts_with("```")
            || (trimmed.starts_with("- ") && trimmed.chars().count() <= 120)
        {
            return;
        }
        let clipped = clip_chars(trimmed, MAX_PASSAGE_CHARS);
        let end_char = start_char + char_len(clipped);
        blocks.push(Block {
            text: clipped.to_string(),
            start: start_char as u64,
            end: end_char as u64,
            heading: heading.clone(),
        });
    };

    // Split on every run of two or more newlines, keeping byte and char offsets in step.
    let mut run_start = 0usize;
    let mut i = 0usize;
    let bytes = markdown.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut j = i;
            while j < bytes.len() && bytes[j] == b'\n' {
                j += 1;
            }
            if j - i >= 2 {
                flush(
                    &markdown[run_start..i],
                    char_cursor + char_len(&markdown[cursor..run_start]),
                );
                // Advance both cursors past the separator run.
                char_cursor += char_len(&markdown[cursor..j]);
                cursor = j;
                run_start = j;
                i = j;
                continue;
            }
            i = j;
            continue;
        }
        i += 1;
    }
    flush(
        &markdown[run_start..],
        char_cursor + char_len(&markdown[cursor..run_start]),
    );
    blocks
}

/// Query tokens used for passage preference. Lowercased, at least two characters, and
/// duplicates dropped; no stopword table, because the preference is a tie-breaker rather than
/// a relevance judgement.
fn query_tokens(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for token in query
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '+')
        .map(|t| t.trim().to_lowercase())
        .filter(|t| t.chars().count() >= 2)
    {
        if !out.contains(&token) {
            out.push(token);
        }
    }
    out
}

/// An excerpt that is mostly markdown link markup is navigation, not evidence.
fn is_link_heavy(text: &str) -> bool {
    let chars = text.chars().count();
    if chars == 0 {
        return true;
    }
    let link_markers = text.matches("](").count() * 10 + text.matches("http").count() * 10;
    link_markers * 2 > chars
}

fn citation_id(url: &str, start: u64) -> String {
    sha256_hex(&format!("{url}#{start}"))[..12].to_string()
}

fn build_citations(results: &[SearchResultItem], evidence: &[EvidenceItem]) -> Vec<Citation> {
    let mut out = Vec::with_capacity(results.len());
    for (index, item) in results.iter().enumerate() {
        let primary = evidence
            .iter()
            .find(|e| e.url == item.url)
            .map(|e| e.citation_id.clone());
        out.push(Citation {
            citation_id: primary,
            index: index as u32 + 1,
            snippet: item.snippet.clone(),
            title: item.title.clone(),
            url: item.url.clone(),
        });
    }
    out
}

/// Map a fetch failure onto the search-side reason. Timeouts keep their own names because a
/// caller may retry them; everything else is one of the three non-timeout classes.
fn failure_reason(code: ErrorCode) -> FetchFailedReason {
    match code {
        ErrorCode::StageTimeout => FetchFailedReason::StageTimeout,
        ErrorCode::Timeout => FetchFailedReason::Timeout,
        ErrorCode::TotalTimeout => FetchFailedReason::TotalTimeout,
        ErrorCode::BlockedByChallenge => FetchFailedReason::BlockedByChallenge,
        ErrorCode::HttpStatus | ErrorCode::NotModified => FetchFailedReason::HttpStatus,
        _ => FetchFailedReason::Error,
    }
}

fn is_timeout(reason: FetchFailedReason) -> bool {
    matches!(
        reason,
        FetchFailedReason::StageTimeout
            | FetchFailedReason::Timeout
            | FetchFailedReason::TotalTimeout
    )
}

fn char_len(text: &str) -> usize {
    text.chars().count()
}

fn clip_chars(text: &str, max: usize) -> &str {
    match text.char_indices().nth(max) {
        Some((at, _)) => &text[..at],
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fast_or_ultra_fast_tier_never_plans_a_read() {
        for depth in [SearchDepth::UltraFast, SearchDepth::Fast] {
            assert_eq!(plan(depth, Some(3), true, Some(3)), ReadPlan::none());
            assert!(!plan(depth, None, true, None).read);
        }
    }

    #[test]
    fn an_explicit_read_plan_is_exact_and_bounded() {
        let explicit = plan(SearchDepth::Balanced, Some(2), false, None);
        assert!(explicit.read);
        assert!(explicit.exact);
        assert_eq!(explicit.limit, 2);
        assert_eq!(
            plan(SearchDepth::Balanced, Some(0), true, None),
            ReadPlan::none()
        );
        // Validation refuses before planning; the planner still clamps defensively.
        assert_eq!(
            plan(SearchDepth::Balanced, Some(99), false, None).limit,
            MAX_READ
        );
    }

    #[test]
    fn a_deep_tier_reads_by_default_and_a_balanced_tier_does_not() {
        assert_eq!(
            plan(SearchDepth::Deep, None, false, None).limit,
            IMPLIED_READ
        );
        assert_eq!(
            plan(SearchDepth::Balanced, None, false, None),
            ReadPlan::none()
        );
        assert!(plan(SearchDepth::Balanced, None, true, None).read);
    }

    #[test]
    fn max_fetches_caps_an_implied_read_and_zero_switches_it_off() {
        assert_eq!(plan(SearchDepth::Deep, None, false, Some(7)).limit, 7);
        assert_eq!(
            plan(SearchDepth::Deep, None, false, Some(0)),
            ReadPlan::none()
        );
    }

    #[test]
    fn read_above_the_cap_is_a_refusal_sentence() {
        assert!(validate_read(3).is_ok());
        assert_eq!(
            validate_read(4).unwrap_err(),
            "read must be a whole number from 0 to 3; got 4"
        );
    }

    #[test]
    fn passages_carry_exact_character_offsets() {
        let markdown = "intro paragraph that is long enough to count as prose, honestly.\n\n\
                        ## Section\n\n\
                        the second paragraph is also long enough to be evidence text here.";
        let blocks = split_passages(markdown);
        assert_eq!(blocks.len(), 2);
        let chars: Vec<char> = markdown.chars().collect();
        for block in &blocks {
            let sliced: String = chars[block.start as usize..block.end as usize]
                .iter()
                .collect();
            assert_eq!(sliced, block.text);
        }
        assert_eq!(blocks[1].heading.as_deref(), Some("Section"));
    }

    #[test]
    fn offsets_are_characters_not_bytes() {
        let first = "数据库的第一段内容足够长可以作为证据使用这是测试。".repeat(2);
        let second = "第二段内容也同样足够长可以用来作为证据使用。".repeat(2);
        let markdown = format!("{first}\n\n## 标题\n\n{second}");
        let blocks = split_passages(&markdown);
        assert_eq!(blocks.len(), 2);
        let chars: Vec<char> = markdown.chars().collect();
        for block in &blocks {
            let sliced: String = chars[block.start as usize..block.end as usize]
                .iter()
                .collect();
            assert_eq!(sliced, block.text);
        }
        assert_eq!(blocks[1].heading.as_deref(), Some("标题"));
        assert!(blocks[1].start > chars.len() as u64 / 2);
    }

    #[test]
    fn chrome_is_not_evidence() {
        let markdown = "\n\n- a short item\n\n| a | b |\n\n```\ncode\n```\n\n# Heading\n\nshort";
        assert!(split_passages(markdown).is_empty());
    }

    #[test]
    fn the_best_passage_prefers_query_terms_then_the_first_block() {
        let markdown = format!(
            "{}\n\n{}",
            "unrelated filler prose ".repeat(4),
            "rust ownership and borrows ".repeat(4)
        );
        let chosen = best_passage(&markdown, "rust borrows", "https://e.test", "T").unwrap();
        assert!(chosen.text.contains("rust ownership"));
        let first = best_passage(&markdown, "nothing matches here", "https://e.test", "T").unwrap();
        assert!(first.text.contains("unrelated filler"));
        assert_eq!(chosen.url, "https://e.test");
    }

    #[test]
    fn a_timeout_marks_the_page_and_nothing_else_is_a_substitute() {
        assert!(is_timeout(FetchFailedReason::Timeout));
        assert!(!is_timeout(FetchFailedReason::HttpStatus));
        assert_eq!(
            failure_reason(ErrorCode::BlockedByChallenge),
            FetchFailedReason::BlockedByChallenge
        );
        assert_eq!(
            failure_reason(ErrorCode::BrowserUnavailable),
            FetchFailedReason::Error
        );
    }

    fn item(url: &str, title: &str, snippet: &str, relevance: f64) -> SearchResultItem {
        SearchResultItem {
            title: title.into(),
            url: url.into(),
            snippet: snippet.into(),
            relevance_score: relevance,
            evidence_score: ferret_core::search::EvidenceScore {
                components: ferret_core::search::EvidenceComponents {
                    base_rrf: relevance,
                    context_cosine: 0.0,
                    cross_encoder: None,
                    domain_quality: 1.0,
                    engine_consensus: 1,
                    lexical_alignment: 1.0,
                    rare_terms: 1.0,
                    recency_boost: 1.0,
                },
                explanation: String::new(),
                r#final: relevance,
            },
            published_date: None,
            freshness_signal: None,
            content_from_snippet: None,
            content_truncated: None,
            markdown_content: None,
            fetch_failed: None,
            cached_at: None,
            image_url: None,
            image_alt: None,
            thumbnail_url: None,
            width: None,
            height: None,
        }
    }

    #[test]
    fn evidence_is_ranked_and_its_span_points_back_into_the_markdown() {
        let low = format!("{} with rust terms", "low page prose ".repeat(5));
        let high = format!("{} with rust terms", "high page prose ".repeat(5));
        let results = vec![
            item("https://low.test", "low", "s", 0.4),
            item("https://high.test", "high", "s", 0.9),
        ];
        let pages = vec![
            ReadPage {
                index: 0,
                url: "https://low.test".into(),
                title: "low".into(),
                markdown: low.clone(),
            },
            ReadPage {
                index: 1,
                url: "https://high.test".into(),
                title: "high".into(),
                markdown: high.clone(),
            },
        ];
        let evidence = evidence_from_pages("rust", &results, &pages, None);
        assert_eq!(evidence.len(), 2);
        assert_eq!(evidence[0].url, "https://high.test");
        assert!(evidence[0].score > evidence[1].score);
        let chars: Vec<char> = high.chars().collect();
        let span = &evidence[0].source_span;
        let quoted: String = chars[span.start as usize..span.end as usize]
            .iter()
            .collect();
        assert_eq!(quoted, evidence[0].excerpt);
    }

    #[test]
    fn the_evidence_budget_is_an_upper_bound_and_drops_the_rest() {
        let markdown = format!("{} with rust terms", "a paragraph of prose ".repeat(20));
        let results = vec![item("https://a.test", "a", "s", 1.0)];
        let pages = vec![ReadPage {
            index: 0,
            url: "https://a.test".into(),
            title: "a".into(),
            markdown,
        }];
        let evidence = evidence_from_pages("rust", &results, &pages, Some(20));
        let used: usize = evidence
            .iter()
            .map(|e| ferret_core::tokens::count_tokens(&e.excerpt))
            .sum();
        assert!(used <= 20, "budget overspent: {used}");
    }

    #[test]
    fn a_page_with_no_substantive_block_contributes_no_evidence() {
        let results = vec![item("https://a.test", "a", "s", 1.0)];
        let pages = vec![ReadPage {
            index: 0,
            url: "https://a.test".into(),
            title: "a".into(),
            markdown: "# Heading\n\n- a\n\n| t |".into(),
        }];
        assert!(evidence_from_pages("rust", &results, &pages, None).is_empty());
    }

    #[test]
    fn a_citation_is_built_for_every_result_even_the_unread_ones() {
        let results = vec![
            item("https://read.test", "read", "s", 1.0),
            item("https://unread.test", "unread", "s", 0.5),
        ];
        let pages = vec![ReadPage {
            index: 0,
            url: "https://read.test".into(),
            title: "read".into(),
            markdown: "a paragraph long enough to be evidence, with rust in it.".into(),
        }];
        let evidence = evidence_from_pages("rust", &results, &pages, None);
        let citations = build_citations(&results, &evidence);
        assert_eq!(citations.len(), 2);
        assert!(citations[0].citation_id.is_some());
        assert!(citations[1].citation_id.is_none());
        assert_eq!(citations[1].index, 2);
    }

    #[test]
    fn a_citation_id_is_stable_for_a_url_and_offset() {
        assert_eq!(
            citation_id("https://example.com", 42),
            citation_id("https://example.com", 42)
        );
        assert_ne!(
            citation_id("https://example.com", 42),
            citation_id("https://example.com", 43)
        );
        assert_eq!(citation_id("https://example.com", 42).len(), 12);
    }
}
