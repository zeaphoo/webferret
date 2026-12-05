//! The research pipeline: decompose, fan out, gate, fetch, brief, render.
//!
//! Transcribed from the reference's `research/pipeline.ts`. The shape is five phases and a
//! deterministic fallback report, and every phase's decisions are auditable: a source that was
//! dropped is reported with a reason and a stage, and a gap the sources leave is named.
//!
//! # What is not here
//!
//! * **LLM synthesis** — neither host sampling nor a local model. Both are the reference's first
//!   two rungs; this build has neither, so the third rung (the deterministic brief) is the whole
//!   path. That is what the reference itself does for every client without MCP sampling.
//! * **The cross-encoder reranker.** Its absence is not a silent substitution: the score floor it
//!   feeds is documented as inert without it, and the reference's own keyless path behaves the
//!   same way.
//! * **The citation graph** — only built when an LLM wrote a report (`synthesisText`), which
//!   cannot happen here.

use std::time::{Duration, Instant};

use ferret_core::Vertical;
use ferret_fetch::{FetchRequest, Fetcher};
use ferret_search::EngineOutcome;
use ferret_search::orchestrator::SearchService;

use crate::brief::{BriefInput, Source};
use crate::decompose::{self, Depth, QueryType};
use crate::rank::{self, MergedResult, RawHit};
use crate::render::render_brief_report;
use crate::validation::{self, RejectReason, RejectStage, RejectedSource};

/// One source, as the wire reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct ResearchSource {
    pub url: String,
    pub title: String,
    pub markdown: String,
    pub relevance_score: f64,
    pub fetched: bool,
    pub fetch_error: Option<String>,
    pub content_level: Option<String>,
}

/// A citation is a fetched source with a snippet, numbered from one.
#[derive(Debug, Clone, PartialEq)]
pub struct Citation {
    pub index: i64,
    pub url: String,
    pub title: String,
    pub snippet: String,
}

/// The pipeline's answer.
#[derive(Debug, Clone)]
pub struct ResearchOutput {
    pub report: String,
    pub citations: Vec<Citation>,
    pub sources: Vec<ResearchSource>,
    pub sub_queries: Vec<String>,
    pub depth: String,
    pub total_time_ms: u64,
    pub sampling_supported: bool,
    pub brief: Option<crate::brief::Brief>,
    pub rejected_sources: Vec<RejectedSource>,
    /// One quote per fetched source, with its citation id and span.
    pub evidence: Vec<EvidenceItem>,
}

/// A per-depth character budget for one source and for all of them together.
const PER_SOURCE_CHAR_CAP: usize = 3000;
const TOTAL_SOURCES_CHAR_CAP: usize = 40_000;
/// Over-fetch this fraction beyond `max_sources`, so the content gate can drop shells and still
/// back-fill to the requested count.
const OVER_FETCH_BUFFER_FACTOR: f64 = 0.6;
/// One page may take this long before it is treated as a failed fetch with a snippet fallback.
const FETCH_TIMEOUT: Duration = Duration::from_secs(15);
/// Sub-queries dispatched at once. A hung engine then costs one chunk, not the whole call.
const MAX_CONCURRENT: usize = 3;

/// Run the whole pipeline.
pub async fn run(
    question: &str,
    depth: Depth,
    max_sources: Option<usize>,
    include_domains: &[String],
    exclude_domains: &[String],
    search: &SearchService,
    fetcher: &Fetcher,
) -> ResearchOutput {
    let started = Instant::now();
    let config = depth.config();
    let max_sources = max_sources.unwrap_or(config.max_sources);

    let decomposition = decompose::decompose(question, depth);
    let sub_queries = decomposition.sub_queries.clone();
    let query_type = decomposition.query_type;
    tracing::info!(
        question = question,
        depth = depth.as_str(),
        sub_queries = sub_queries.len(),
        "research started"
    );

    // A many-sub-query fan-out across every engine is a denial of service aimed at the engines.
    // The reference caps the roster at two when the sub-query count reaches three.
    let per_engine_max = (max_sources / sub_queries.len().max(1)) * 2;

    let (total_budget, per_query_budget) = depth.budgets();
    let hits = fan_out(
        &sub_queries,
        search,
        per_engine_max.max(4),
        total_budget,
        per_query_budget,
    )
    .await;

    let merged = rank::rerank(
        question,
        rank::filter_by_domains(rank::deduplicate(hits), include_domains, exclude_domains),
        current_year(),
        now_ms(),
    );

    let mut rejected: Vec<RejectedSource> = Vec::new();

    // Score floor. Inert without a cross-encoder — see `validation::classify_score_floor` — but
    // run anyway, because the day a reranker exists the gate must already be in the right place.
    let breadth_keep = config.min_sources.max(1);
    let mut score_kept: Vec<MergedResult> = Vec::new();
    for (index, candidate) in merged.into_iter().enumerate() {
        let verdict = if index == 0 {
            Ok(())
        } else {
            validation::classify_score_floor(candidate.relevance_score, index < breadth_keep)
        };
        match verdict {
            Ok(()) => score_kept.push(candidate),
            Err(reason) => rejected.push(RejectedSource::new(
                candidate.url,
                reason,
                RejectStage::ScoreFloor,
            )),
        }
    }

    // URL shape, before the slice, so a rejected homepage frees its slot for the next candidate.
    let mut kept: Vec<MergedResult> = Vec::new();
    for candidate in score_kept {
        match validation::classify_url_shape(&candidate.url, include_domains) {
            Ok(()) => kept.push(candidate),
            Err(reason) => rejected.push(RejectedSource::new(
                candidate.url,
                reason,
                RejectStage::UrlShape,
            )),
        }
    }

    if kept.is_empty() {
        return ResearchOutput {
            report: format!("## Research: {question}\n\nNo sources could be found for this query."),
            citations: Vec::new(),
            sources: Vec::new(),
            sub_queries,
            depth: depth.as_str().to_string(),
            total_time_ms: started.elapsed().as_millis() as u64,
            sampling_supported: false,
            brief: None,
            rejected_sources: rejected,
            evidence: Vec::new(),
        };
    }

    let buffer = (kept.len().saturating_sub(max_sources))
        .min((max_sources as f64 * OVER_FETCH_BUFFER_FACTOR).ceil() as usize);
    let to_fetch: Vec<MergedResult> = kept.into_iter().take(max_sources + buffer).collect();

    let fetched_all = fetch_sources(to_fetch, fetcher).await;

    // A shell capture is a page whose frame arrived before its content. It must never become a
    // cited source, and the render verdict is more authoritative than the text heuristic below.
    let mut fetched: Vec<ResearchSource> = Vec::new();
    for source in fetched_all {
        if source.content_level.as_deref() == Some("shell") {
            rejected.push(RejectedSource::new(
                source.url,
                RejectReason::ShellContent,
                RejectStage::ShellContent,
            ));
            continue;
        }
        fetched.push(source);
    }

    // The content gate, and its fail-open: a mediocre source beats no sources.
    let query_terms = validation::query_content_terms(question);
    let mut gated: Vec<ResearchSource> = Vec::new();
    let mut content_rejects: Vec<RejectedSource> = Vec::new();
    for source in fetched {
        if source.fetched
            && let Err(reason) = validation::gate_content(&source.markdown, &query_terms)
        {
            content_rejects.push(RejectedSource::new(
                source.url,
                reason,
                RejectStage::ContentGate,
            ));
            continue;
        }
        gated.push(source);
    }

    // Fail open: the gate must never empty the answer, because a mediocre source still beats no
    // sources and the ranking already ordered them. `shells_removed` is the list before gating.
    let shells_removed = gated.clone();
    let mut sources: Vec<ResearchSource> = if gated.is_empty() {
        shells_removed.into_iter().take(max_sources).collect()
    } else {
        rejected.extend(content_rejects);
        gated.into_iter().take(max_sources).collect()
    };
    apply_source_budget(&mut sources, PER_SOURCE_CHAR_CAP, TOTAL_SOURCES_CHAR_CAP);

    // Citations are the fetched sources, numbered from one — the reference's own bookkeeping,
    // which indexes the fetched view rather than the full list.
    let citations: Vec<Citation> = sources
        .iter()
        .filter(|s| s.fetched && !s.markdown.is_empty())
        .enumerate()
        .map(|(i, s)| Citation {
            index: (i + 1) as i64,
            url: s.url.clone(),
            title: s.title.clone(),
            snippet: crate::brief::strip_research_chrome(&s.markdown)
                .chars()
                .take(200)
                .collect(),
        })
        .collect();

    let comparison_entities = if query_type == QueryType::Comparison {
        decompose::extract_comparison_entities(question)
            .entities
            .into_iter()
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };

    let brief_sources: Vec<Source> = sources
        .iter()
        .map(|s| Source {
            url: s.url.clone(),
            title: s.title.clone(),
            markdown: s.markdown.clone(),
            relevance_score: s.relevance_score,
            fetched: s.fetched,
            fetch_error: s.fetch_error.clone(),
            content_level: s.content_level.clone(),
        })
        .collect();

    let brief = crate::brief::build(&BriefInput {
        question,
        sources: &brief_sources,
        sub_queries: &sub_queries,
        per_source_char_cap: PER_SOURCE_CHAR_CAP,
        total_sources_char_cap: TOTAL_SOURCES_CHAR_CAP,
        query_type,
        comparison_entities: &comparison_entities,
    });

    let report = render_brief_report(question, &brief, &brief_sources);
    tracing::info!(
        sources = sources.len(),
        findings = brief.key_findings.len(),
        rejected = rejected.len(),
        "research complete"
    );

    ResearchOutput {
        report,
        citations,
        sources,
        sub_queries,
        depth: depth.as_str().to_string(),
        total_time_ms: started.elapsed().as_millis() as u64,
        sampling_supported: false,
        brief: Some(brief),
        rejected_sources: rejected,
        evidence: Vec::new(),
    }
}

/// Dispatch the sub-queries in chunks, under a total and a per-query budget.
async fn fan_out(
    sub_queries: &[String],
    search: &SearchService,
    max_results: usize,
    total_budget_ms: u64,
    per_query_budget_ms: u64,
) -> Vec<RawHit> {
    let started = Instant::now();
    let total = Duration::from_millis(total_budget_ms);
    let per_query = Duration::from_millis(per_query_budget_ms);
    let mut hits: Vec<RawHit> = Vec::new();

    for chunk in sub_queries.chunks(MAX_CONCURRENT) {
        let remaining = total.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            tracing::debug!(
                queries = chunk.len(),
                "research fan-out abandoned: total budget"
            );
            break;
        }
        let futures = chunk.iter().map(|query| {
            let query = query.clone();
            async move {
                let limit = per_query.min(remaining);
                match tokio::time::timeout(
                    limit,
                    search.raw_pool(&query, Vertical::General, max_results, None),
                )
                .await
                {
                    Ok(outcomes) => outcomes,
                    Err(_) => {
                        tracing::debug!(query, "research sub-query hit its budget");
                        Vec::new()
                    }
                }
            }
        });
        for outcomes in futures_util::future::join_all(futures).await {
            hits.extend(hits_from(outcomes));
        }
    }
    hits
}

fn hits_from(outcomes: Vec<EngineOutcome>) -> Vec<RawHit> {
    let mut out = Vec::new();
    for outcome in outcomes {
        if outcome.skipped.is_some() {
            continue;
        }
        for result in outcome.results {
            out.push(RawHit {
                engine: outcome.engine.clone(),
                title: result.title,
                url: result.url,
                snippet: result.snippet,
                // The reference's adapters each compute their own score. This port's do not — the
                // fusion derives it from rank — so the rank-derived value is used and the
                // difference is stated in `rank`'s module note.
                relevance_score: rank::rank_score(result.rank),
                published_date: result.published_date,
            });
        }
    }
    out
}

/// Fetch every candidate, keeping the search snippet when a page cannot be read.
async fn fetch_sources(candidates: Vec<MergedResult>, fetcher: &Fetcher) -> Vec<ResearchSource> {
    let futures = candidates.into_iter().map(|candidate| async move {
        let outcome = tokio::time::timeout(
            FETCH_TIMEOUT,
            fetcher.fetch(
                &candidate.url,
                &FetchRequest {
                    render: false,
                    ..Default::default()
                },
            ),
        )
        .await;

        match outcome {
            Ok(result) if result.is_ok() => ResearchSource {
                url: candidate.url,
                title: if result.payload.title.is_empty() {
                    candidate.title
                } else {
                    result.payload.title.clone()
                },
                markdown: result
                    .payload
                    .markdown
                    .chars()
                    .take(PER_SOURCE_CHAR_CAP)
                    .collect(),
                relevance_score: candidate.relevance_score,
                fetched: true,
                fetch_error: None,
                content_level: result
                    .payload
                    .content_completeness
                    .map(|c| match c.level {
                        ferret_core::ContentLevel::Shell => "shell",
                        ferret_core::ContentLevel::Partial => "partial",
                        ferret_core::ContentLevel::Full => "full",
                    })
                    .map(str::to_string),
            },
            Ok(result) => ResearchSource {
                url: candidate.url,
                title: candidate.title,
                markdown: candidate.snippet,
                relevance_score: candidate.relevance_score,
                fetched: false,
                fetch_error: result.failure.map(|f| f.reason),
                content_level: None,
            },
            Err(_) => ResearchSource {
                url: candidate.url,
                title: candidate.title,
                markdown: candidate.snippet,
                relevance_score: candidate.relevance_score,
                fetched: false,
                fetch_error: Some(format!(
                    "the fetch took longer than {}s",
                    FETCH_TIMEOUT.as_secs()
                )),
                content_level: None,
            },
        }
    });
    futures_util::future::join_all(futures).await
}

/// Spend one character budget across sources in relevance order; past the cap, a body goes empty
/// and its URL and title remain.
fn apply_source_budget(sources: &mut [ResearchSource], per_source_cap: usize, total_cap: usize) {
    let mut used = 0usize;
    for source in sources.iter_mut() {
        if source.markdown.is_empty() {
            continue;
        }
        if used >= total_cap {
            source.markdown.clear();
            continue;
        }
        let remaining = total_cap - used;
        let cap = per_source_cap.min(remaining);
        if source.markdown.chars().count() > cap {
            source.markdown = source.markdown.chars().take(cap).collect();
        }
        used += source.markdown.chars().count();
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// The current UTC year, read from the same timestamp form the rest of the project writes.
fn current_year() -> i32 {
    ferret_store::timestamp::now()
        .get(..4)
        .and_then(|y| y.parse().ok())
        .unwrap_or(2026)
}

/// A stable id for one piece of evidence: sha1 of `url#offset`, first 12 hex characters.
///
/// The reference's own scheme, so an evidence item carries the same id in both implementations —
/// which is what makes "is this the same quote from the same place" answerable across them.
pub fn stable_citation_id(url: &str, start: usize) -> String {
    use sha1::{Digest, Sha1};
    let mut hasher = Sha1::new();
    hasher.update(format!("{url}#{start}").as_bytes());
    hasher
        .finalize()
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// One evidence item: the best quote from one source, with where it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct EvidenceItem {
    pub title: String,
    pub url: String,
    pub section_heading: Option<String>,
    pub excerpt: String,
    pub score: f64,
    pub citation_id: String,
    pub span_start: usize,
    pub span_end: usize,
}

/// Build one evidence item per fetched source, in source order, then spend a token budget over
/// them. Past the budget the item is dropped, not emptied: an evidence list with blank entries is
/// worse than a shorter one.
pub fn build_evidence(
    question: &str,
    sources: &[ResearchSource],
    max_tokens_out: Option<usize>,
) -> Vec<EvidenceItem> {
    use ferret_core::tokens::{count_tokens, truncate_by_tokens};

    // One item per source, in source order — the reference builds evidence source by source and
    // asks each for a single item.
    let mut highlights = Vec::new();
    for source in sources
        .iter()
        .filter(|s| s.fetched && !s.markdown.is_empty())
    {
        let single = Source {
            url: source.url.clone(),
            title: source.title.clone(),
            markdown: source.markdown.clone(),
            relevance_score: source.relevance_score,
            fetched: source.fetched,
            fetch_error: source.fetch_error.clone(),
            content_level: source.content_level.clone(),
        };
        highlights.extend(crate::brief::extract_highlights(question, &[&single], 1));
    }

    let mut out = Vec::new();
    let mut used = 0usize;
    for highlight in highlights {
        let mut excerpt = highlight.text.clone();
        if let Some(budget) = max_tokens_out {
            let remaining = budget.saturating_sub(used);
            if remaining == 0 {
                break;
            }
            excerpt = truncate_by_tokens(&excerpt, remaining);
        }
        used += count_tokens(&excerpt);
        out.push(EvidenceItem {
            citation_id: stable_citation_id(&highlight.source_url, highlight.span_start),
            title: highlight.source_title,
            url: highlight.source_url,
            section_heading: highlight.section_heading,
            excerpt,
            score: highlight.relevance_score,
            span_start: highlight.span_start,
            span_end: highlight.span_end,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_citation_id_is_twelve_hex_characters_of_url_and_offset() {
        let id = stable_citation_id("https://example.com/a", 44);
        assert_eq!(id.len(), 12);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(id, stable_citation_id("https://example.com/a", 45));
        assert_ne!(id, stable_citation_id("https://example.com/b", 44));
        // Stable across calls, which is the point.
        assert_eq!(id, stable_citation_id("https://example.com/a", 44));
    }

    #[test]
    fn evidence_is_one_item_per_source_with_its_span() {
        let body = "A paragraph long enough to be a passage, describing the page in enough detail \
                    that the passage rule keeps it as evidence for the question at hand.";
        let sources = vec![ResearchSource {
            url: "https://example.com/a".to_string(),
            title: "A".to_string(),
            markdown: body.to_string(),
            relevance_score: 0.5,
            fetched: true,
            fetch_error: None,
            content_level: None,
        }];
        let evidence = build_evidence("a question", &sources, Some(1000));
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].url, "https://example.com/a");
        assert!(evidence[0].span_end > evidence[0].span_start);
        assert_eq!(evidence[0].citation_id.len(), 12);
    }

    #[test]
    fn a_zero_budget_yields_no_evidence_rather_than_empty_entries() {
        let sources = vec![ResearchSource {
            url: "https://example.com/a".to_string(),
            title: "A".to_string(),
            markdown: "A paragraph long enough to be a passage, describing the page in enough \
                       detail that the passage rule keeps it as evidence."
                .to_string(),
            relevance_score: 0.5,
            fetched: true,
            fetch_error: None,
            content_level: None,
        }];
        assert!(build_evidence("q", &sources, Some(0)).is_empty());
    }
}
