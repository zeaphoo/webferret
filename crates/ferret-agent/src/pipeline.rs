//! The pipeline: plan, execute, synthesise, and report the steps that got there.
//!
//! Transcribed from the reference's `agent/pipeline.ts`, with its synthesis ladder cut short at the
//! only rung this build has. The reference tries, in order: a configured LLM provider, host
//! sampling, a local model tier, and finally [`build_fallback_synthesis`] — a deterministic listing
//! of what was gathered. No key, no sampling client and no local model means the last rung, which
//! is also what a reference install reaches with no configuration at all.
//!
//! # What that costs, said in the response rather than in a comment
//!
//! `sampling_supported: false` on every response, and the result opens with `## Results: <prompt>`
//! — the reference's own fallback heading — so a caller can tell prose composed by a model from
//! prose assembled by a program. The alternative, a plausible-sounding paragraph with nothing
//! behind it, is the one thing an agent that cannot think must not do.
//!
//! # Steps are part of the contract
//!
//! `plan`, `search`, `fetch`, `synthesize` — each with a duration. A caller seeing three sources
//! and no explanation cannot tell "the search reached nothing" from "every fetch timed out", and
//! the reference's own comment records that lesson: both used to collapse into one blank message.

use std::time::Instant;

use ferret_fetch::Fetcher;
use ferret_search::SearchService;

use crate::execute::{AgentSource, AgentStep, ExecutionBudget, StepAction, execute_plan};
use crate::plan::{AgentPlan, plan_execution};

/// Pages fetched when the caller does not say. Small on purpose: the reference lowered it to 3
/// after 10 blew the token budget on long runs, and a shorter answer that fits is worth more than
/// a longer one that does not.
pub const DEFAULT_MAX_PAGES: usize = 3;
/// Wall clock for one run when the caller does not say.
pub const DEFAULT_MAX_TIME_MS: u64 = 60_000;
/// Evidence budget when the caller does not say.
pub const DEFAULT_MAX_TOKENS_OUT: usize = 4_000;
/// The most pages one run may ask for.
pub const MAX_PAGES_LIMIT: usize = 100;
/// The longest run one caller may ask for.
pub const MAX_TIME_LIMIT_MS: u64 = 600_000;

/// What the pipeline produced, before the tool layer adds evidence and enforces the envelope.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PipelineOutput {
    pub result: String,
    pub sources: Vec<AgentSource>,
    pub pages_fetched: usize,
    pub steps: Vec<AgentStep>,
    pub total_time_ms: u64,
    /// Always false: see the module note.
    pub sampling_supported: bool,
    pub warning: Option<String>,
    /// A schema was requested and could not be honoured. Reported through `warning`, exactly as
    /// the reference reports a schema request that reached no fetched source.
    pub schema_requested: bool,
}

/// Run one agent request.
pub async fn run(
    prompt: &str,
    seed_urls: &[String],
    max_pages: Option<usize>,
    max_time_ms: Option<u64>,
    schema: Option<&serde_json::Value>,
    search: &SearchService,
    fetcher: &Fetcher,
) -> PipelineOutput {
    let started = Instant::now();
    let max_pages = max_pages.unwrap_or(DEFAULT_MAX_PAGES);
    let max_time_ms = max_time_ms.unwrap_or(DEFAULT_MAX_TIME_MS);
    let budget = ExecutionBudget {
        max_pages,
        deadline: started + std::time::Duration::from_millis(max_time_ms),
    };

    let mut steps = Vec::new();

    let plan_started = Instant::now();
    let plan: AgentPlan = plan_execution(prompt, seed_urls);
    let mut plan_step = plan_step(&plan);
    plan_step.time_ms = plan_started.elapsed().as_millis() as u64;
    steps.push(plan_step);
    if !plan.excluded_urls.is_empty() {
        tracing::info!(
            excluded = plan.excluded_urls.len(),
            "agent: seed URL(s) dropped by the relevance filter"
        );
    }

    let executed = execute_plan(&plan, search, fetcher, budget, prompt).await;
    steps.extend(executed.steps);

    let sources = executed.sources;
    let pages_fetched = sources.iter().filter(|s| s.fetched).count();

    // A schema request cannot be honoured: structured extraction (`extract --mode schema`, the
    // shared grid matcher) is not implemented in this build. The reference already has a path for
    // "schema asked for, cannot be honoured" — it says so in `warning` and returns free text rather
    // than emitting a typed object that does not match — so that is the path taken here, with the
    // reason named instead of pretending a page had no matching fields.
    let mut schema_warning = None;
    if schema.is_some() {
        schema_warning = Some(
            "schema requested but structured extraction is not implemented in this build — \
             returning a free-text result instead of structured data (see `extract --mode schema`)"
                .to_string(),
        );
    }

    let synth_started = Instant::now();
    let result = synthesize(prompt, &sources);
    let result_len = result.chars().count();
    steps.push(AgentStep {
        action: StepAction::Synthesize,
        detail: format!("Produced {result_len} char result (evidence fallback)"),
        time_ms: synth_started.elapsed().as_millis() as u64,
    });

    let partial_fail_warning = if !sources.is_empty() && pages_fetched == 0 {
        Some(format!(
            "fetch failed for all {} candidate page(s); no content available for synthesis",
            sources.len()
        ))
    } else {
        None
    };

    PipelineOutput {
        result,
        sources,
        pages_fetched,
        steps,
        total_time_ms: started.elapsed().as_millis() as u64,
        sampling_supported: false,
        // Schema wins over partial failure: it is the caller's own request going unmet, which is
        // more actionable than the fetches that may be the reason it could not be met.
        warning: schema_warning.or(partial_fail_warning),
        schema_requested: schema.is_some(),
    }
}

/// The plan step, in the reference's exact wording — including which of its two planners ran.
///
/// A function rather than an inline `format!` because the wording is compared against a capture:
/// `Generated 5 searches, 0 URLs (keyword extraction)` is the sentence the reference emits, and a
/// test that rebuilt the string from its parts would pass while the two implementations said
/// different things.
pub fn plan_step(plan: &AgentPlan) -> AgentStep {
    AgentStep {
        action: StepAction::Plan,
        detail: format!(
            "Generated {} searches, {} URLs ({})",
            plan.searches.len(),
            plan.urls.len(),
            if plan.sampling_used {
                "via sampling"
            } else {
                "keyword extraction"
            }
        ),
        time_ms: 0,
    }
}

/// The last rung of the reference's ladder, and here the only one.
///
/// The text is a listing, not a summary: it names the prompt, counts the sources, and quotes each
/// one's opening `MAX_SOURCE_CHARS`. The reference's constants are kept so the two implementations
/// answer in the same shape — including the `...` that marks a cut body — because a caller that
/// parses one of them should not have to parse the other differently.
pub fn synthesize(prompt: &str, sources: &[AgentSource]) -> String {
    let with_content: Vec<&AgentSource> = sources.iter().filter(|s| s.has_content()).collect();

    if with_content.is_empty() {
        // Never claim "no data" when the planner did surface candidates: count the attempts and
        // quote up to three reasons, so "every fetch failed" is distinguishable from "the search
        // found nothing".
        if sources.is_empty() {
            return "No data could be gathered for this request.".to_string();
        }
        let failed = sources.iter().filter(|s| !s.fetched).count();
        let reasons: Vec<&str> = sources
            .iter()
            .filter_map(|s| s.fetch_error.as_deref())
            .filter(|e| !e.is_empty())
            .take(3)
            .collect();
        let clause = if reasons.is_empty() {
            String::new()
        } else {
            format!(" (e.g. {})", reasons.join("; "))
        };
        return format!(
            "Attempted {} page(s) but {failed} fetch(es) failed{clause}. \
             0 of {} pages yielded content — try again with a broader query, different URLs, or \
             check upstream availability.",
            sources.len(),
            sources.len()
        );
    }

    let header = format!(
        "## Results: {prompt}\n\nGathered from {} source(s):\n\n",
        with_content.len()
    );
    let mut result = header.clone();
    let mut remaining = MAX_TOTAL_CHARS.saturating_sub(header.chars().count());

    for (i, source) in with_content.iter().enumerate() {
        let block_header = format!(
            "### [{}] {}\n**URL:** {}\n\n",
            i + 1,
            source.title,
            source.url
        );
        if remaining < block_header.chars().count() + 20 {
            break;
        }
        result.push_str(&block_header);
        remaining -= block_header.chars().count();

        let budget = remaining
            .saturating_sub(10)
            .min(source.markdown_content.chars().count())
            .min(MAX_SOURCE_CHARS);
        if budget > 0 {
            let body: String = source.markdown_content.chars().take(budget).collect();
            let body = if body.chars().count() < source.markdown_content.chars().count() {
                // The reference cuts three characters back before appending the ellipsis, so the
                // block never grows past its budget.
                let keep = budget.saturating_sub(3);
                format!(
                    "{}...",
                    source
                        .markdown_content
                        .chars()
                        .take(keep)
                        .collect::<String>()
                )
            } else {
                body
            };
            remaining = remaining.saturating_sub(body.chars().count() + 2);
            result.push_str(&body);
            result.push_str("\n\n");
        }
    }

    result.trim_end().to_string()
}

/// Characters per source in the fallback listing. The reference's constant.
pub const MAX_SOURCE_CHARS: usize = 1_500;
/// Characters for the whole fallback listing. The reference's constant.
pub const MAX_TOTAL_CHARS: usize = 6_000;
