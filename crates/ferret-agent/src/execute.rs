//! Carrying out a plan: search, then fetch, then say what happened at each step.
//!
//! Transcribed from the reference's `agent/executor.ts`. Three phases and a budget:
//!
//! 1. **Search** every query against every engine in the vertical's pool, merge the results on
//!    their URL, and re-rank them with [`crate::rank`] — the agent does not use the orchestrator's
//!    fusion, so none of the ranker's brand-collision defences would apply without that hook.
//! 2. **Fetch** the first `max_pages` URLs. Seed URLs are queued first, so the budget truncates
//!    search hits rather than the pages the caller named.
//! 3. **Score** the fetched pages against the prompt — but only when a reranker is configured.
//!    This build has none (`reranker = none`), which is the reference's own condition for skipping
//!    the filter: its comment says the token-overlap fallback "is too noisy to drop sources from on
//!    its own". So every fetched page survives here, exactly as it does for a reference install
//!    without the ONNX subprocess.
//!
//! The step list is part of the answer. A caller that gets three sources and no explanation cannot
//! tell "the search found nothing" from "every fetch timed out", and the reference learned that
//! lesson the hard way — its synthesis text counts the attempts for the same reason.

use std::time::{Duration, Instant};

use ferret_core::Vertical;
use ferret_fetch::{FetchRequest, Fetcher};
use ferret_search::SearchService;
use ferret_search::dedup::{RawHit, deduplicate, rank_score};
use ferret_search::intent::{Offset, classify_at};

use crate::plan::AgentPlan;
use crate::rank::rank_agent_search_results;

/// How long one page fetch may take before it is abandoned.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(15);
/// A fetch is never given less than this, even when the plan's deadline is nearly spent: a
/// 20 ms fetch is a guaranteed failure, and a guaranteed failure costs a step for nothing.
pub const MIN_FETCH_TIMEOUT: Duration = Duration::from_secs(1);
/// Results asked of each engine per query.
pub const RESULTS_PER_ENGINE: usize = 10;

/// One page the agent tried to read.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentSource {
    pub url: String,
    pub title: String,
    pub markdown_content: String,
    pub fetched: bool,
    /// Why the fetch failed, when it did. A sentence the caller can act on, not a status code.
    pub fetch_error: Option<String>,
}

impl AgentSource {
    /// True when this source can contribute to an answer: it was fetched and it has body text.
    pub fn has_content(&self) -> bool {
        self.fetched && !self.markdown_content.is_empty()
    }
}

/// Which phase a step belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepAction {
    Plan,
    Search,
    Fetch,
    Extract,
    Synthesize,
}

impl StepAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Search => "search",
            Self::Fetch => "fetch",
            Self::Extract => "extract",
            Self::Synthesize => "synthesize",
        }
    }
}

/// One thing the pipeline did, how long it took, and how it went.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentStep {
    pub action: StepAction,
    pub detail: String,
    pub time_ms: u64,
}

/// What the executor may spend.
#[derive(Debug, Clone, Copy)]
pub struct ExecutionBudget {
    pub max_pages: usize,
    /// The wall-clock instant the plan's time budget runs out.
    pub deadline: Instant,
}

impl ExecutionBudget {
    pub fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    pub fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }
}

/// What the executor produced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExecutionResult {
    pub sources: Vec<AgentSource>,
    pub steps: Vec<AgentStep>,
}

/// Run the plan. Never fails: a search that reaches nothing and a fetch that times out are both
/// outcomes the synthesis step has something to say about, and an executor that returned `Err`
/// would lose the steps that explain it.
pub async fn execute_plan(
    plan: &AgentPlan,
    search: &SearchService,
    fetcher: &Fetcher,
    budget: ExecutionBudget,
    prompt: &str,
) -> ExecutionResult {
    let mut steps = Vec::new();
    let mut urls: Vec<String> = plan.urls.clone();

    if !plan.searches.is_empty() {
        let started = Instant::now();
        let found = execute_searches(&plan.searches, search, &budget, prompt).await;
        steps.push(AgentStep {
            action: StepAction::Search,
            detail: format!(
                "Searched {} queries, found {} results",
                plan.searches.len(),
                found.len()
            ),
            time_ms: started.elapsed().as_millis() as u64,
        });
        for result in &found {
            if !urls.contains(&result.url) {
                urls.push(result.url.clone());
            }
        }
    }

    if urls.is_empty() {
        return ExecutionResult {
            sources: Vec::new(),
            steps,
        };
    }

    let to_fetch: Vec<String> = urls.into_iter().take(budget.max_pages).collect();
    let started = Instant::now();
    let sources = fetch_pages(&to_fetch, fetcher, budget).await;
    steps.push(AgentStep {
        action: StepAction::Fetch,
        detail: format!(
            "Fetched {}/{} pages",
            sources.iter().filter(|s| s.fetched).count(),
            to_fetch.len()
        ),
        time_ms: started.elapsed().as_millis() as u64,
    });

    // The post-fetch relevance filter is skipped, by the reference's own rule: it only runs when a
    // real reranker is configured, because the token-overlap fallback is too noisy to drop sources
    // from. `reranker = none` here, so every fetched page survives — and the captures were taken
    // with the reference in the same mode.
    ExecutionResult { sources, steps }
}

/// Search every query against the pool, merge on URL, and re-rank.
///
/// Queries run concurrently, as they do in the reference; the deadline is checked per query so a
/// spent budget stops scheduling new work rather than aborting a search mid-flight.
async fn execute_searches(
    queries: &[String],
    search: &SearchService,
    budget: &ExecutionBudget,
    rank_prompt: &str,
) -> Vec<ferret_search::dedup::MergedResult> {
    let vertical: Vertical = classify_at(rank_prompt, None, Offset::now()).0;

    let futures = queries.iter().map(|query| async move {
        if budget.expired() {
            return Vec::new();
        }
        let outcomes = search
            .raw_pool(query, vertical, RESULTS_PER_ENGINE, None)
            .await;
        let mut hits = Vec::new();
        for outcome in outcomes {
            if let Some(skip) = &outcome.skipped {
                tracing::debug!(
                    engine = %outcome.engine,
                    reason = %skip.reason.as_str(),
                    "agent: engine skipped"
                );
                continue;
            }
            for result in outcome.results {
                hits.push(RawHit {
                    engine: outcome.engine.clone(),
                    title: result.title,
                    url: result.url,
                    snippet: result.snippet,
                    relevance_score: rank_score(result.rank),
                    published_date: result.published_date,
                });
            }
        }
        hits
    });

    let all: Vec<RawHit> = futures_util::future::join_all(futures)
        .await
        .into_iter()
        .flatten()
        .collect();

    let merged = deduplicate(all);
    // The reference ranks with the prompt when there is one and with the joined queries when
    // there is not, so an empty prompt cannot silently disable the ranker.
    let rank_query = if rank_prompt.trim().is_empty() {
        queries.join(" ")
    } else {
        rank_prompt.to_string()
    };
    rank_agent_search_results(&rank_query, merged)
}

/// Fetch every URL concurrently, giving up on the whole phase when the budget runs out.
async fn fetch_pages(
    urls: &[String],
    fetcher: &Fetcher,
    budget: ExecutionBudget,
) -> Vec<AgentSource> {
    let futures = urls.iter().map(|url| async move {
        if budget.expired() {
            return AgentSource {
                url: url.clone(),
                title: String::new(),
                markdown_content: String::new(),
                fetched: false,
                fetch_error: Some("budget exceeded".to_string()),
            };
        }

        let timeout = budget.remaining().max(MIN_FETCH_TIMEOUT).min(FETCH_TIMEOUT);

        match tokio::time::timeout(timeout, fetcher.fetch(url, &FetchRequest::default())).await {
            Err(_) => AgentSource {
                url: url.clone(),
                title: String::new(),
                markdown_content: String::new(),
                fetched: false,
                fetch_error: Some("fetch timeout".to_string()),
            },
            Ok(outcome) => {
                let payload = outcome.payload;
                match outcome.failure {
                    Some(failure) => AgentSource {
                        url: url.clone(),
                        title: payload.title,
                        markdown_content: String::new(),
                        fetched: false,
                        fetch_error: Some(failure.reason),
                    },
                    None => AgentSource {
                        url: payload.url.clone(),
                        title: payload.title,
                        markdown_content: payload.markdown,
                        fetched: true,
                        fetch_error: None,
                    },
                }
            }
        }
    });

    futures_util::future::join_all(futures).await
}
