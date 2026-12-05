//! `agent`: plan, gather, and say plainly that no model wrote the answer.
//!
//! The reference's tenth tool. Its ladder is: a configured LLM provider, then the MCP client's own
//! sampling, then a local model tier, then a deterministic listing of what was gathered. This build
//! has the last rung only, so every response says `sampling_supported: false` and the result opens
//! with the reference's own `## Results:` heading — a caller can tell prose composed by a model
//! from prose assembled by a program, which is the one thing an agent that cannot think must not
//! hide.
//!
//! # What is not here, and what happens instead
//!
//! * **Sampling planning and sampling synthesis** — no sampling client. The planner runs the
//!   reference's keyword fallback, which is what the reference does for any client without
//!   sampling.
//! * **`schema`** — structured extraction is not ported (`extract --mode schema` says the same).
//!   A request carrying one gets free text plus a `warning` naming the gap, which is the shape the
//!   reference already uses when a schema cannot be honoured.
//! * **The cross-encoder reranker, and therefore the post-fetch relevance filter** — the reference
//!   only filters when a reranker is configured, because its token-overlap fallback "is too noisy
//!   to drop sources from on its own". Same condition, same consequence: every fetched page
//!   survives.
//! * **`citation_format`** — citations are rendered as the reference renders them by default
//!   (`[N]` in text, ids on the evidence items). The `json` and `anthropic_tags` styles are not
//!   implemented and are refused by name rather than silently rendered as numbered.

pub mod evidence;
pub mod execute;
pub mod pipeline;
pub mod plan;
pub mod rank;
pub mod relevance;

use std::time::Instant;

use ferret_config::Config;
use ferret_core::{ErrorCode, Stage, ToolError};
use ferret_fetch::ssrf::{Ssrf, guard_fetch_url};
use ferret_fetch::{FetchRequest, Fetcher};
use ferret_search::SearchService;

pub use execute::{AgentSource, AgentStep, StepAction};
pub use pipeline::{DEFAULT_MAX_PAGES, DEFAULT_MAX_TIME_MS, MAX_PAGES_LIMIT, MAX_TIME_LIMIT_MS};

/// What `agent` was asked for.
#[derive(Debug, Clone, Default)]
pub struct AgentRequest {
    pub prompt: String,
    /// Seed URLs the caller named. Fetched before anything a search finds.
    pub urls: Vec<String>,
    pub max_pages: Option<usize>,
    pub max_time_ms: Option<u64>,
    /// A JSON Schema to extract into. Accepted, and refused by name: see the module note.
    pub schema: Option<serde_json::Value>,
    pub max_tokens_out: Option<usize>,
    pub include_full_markdown: bool,
    /// Progress notifications were requested. Accepted and recorded, never sent: this build has
    /// no MCP progress channel, and a `stream: true` that silently did nothing would be worse than
    /// one that says it is not implemented.
    pub stream: bool,
    /// How citations should be rendered. Only `numbered` is implemented.
    pub citation_format: Option<String>,
}

/// What `agent` produced.
///
/// The wire shape is [`ferret_core::types::agent::AgentOutput`], produced by [`AgentOutput::to_wire`]
/// from the generated contract — one projection, so the MCP tool, the CLI and the token envelope
/// can never disagree about what the response looks like.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentOutput {
    pub result: String,
    pub sources: Vec<AgentSource>,
    pub pages_fetched: usize,
    pub steps: Vec<AgentStep>,
    pub total_time_ms: u64,
    pub response_time_ms: u64,
    pub sampling_supported: bool,
    pub warning: Option<String>,
    pub evidence: Vec<ferret_search::evidence::EvidenceItem>,
}

impl AgentOutput {
    /// Project onto the generated contract.
    ///
    /// The two differences from the internal struct are both conditional-on-the-wire fields:
    /// `evidence` is omitted rather than sent empty (an empty array reads as "these sources had
    /// nothing to quote"), and every conditional field is `Option` in the contract because a
    /// capture without it exists.
    pub fn to_wire(&self) -> ferret_core::types::agent::AgentOutput {
        use ferret_core::types::agent as wire;
        wire::AgentOutput {
            error: None,
            evidence: if self.evidence.is_empty() {
                None
            } else {
                Some(
                    self.evidence
                        .iter()
                        .map(|item| wire::EvidenceItem {
                            citation_id: item.citation_id.clone(),
                            excerpt: item.excerpt.clone(),
                            score: item.score,
                            section_heading: item.section_heading.clone(),
                            source_span: wire::SourceSpan {
                                start: item.span_start as u64,
                                end: item.span_end as u64,
                            },
                            title: item.title.clone(),
                            url: item.url.clone(),
                        })
                        .collect(),
                )
            },
            pages_fetched: self.pages_fetched as i64,
            response_time_ms: Some(self.response_time_ms),
            result: self.result.clone(),
            sampling_supported: self.sampling_supported,
            sources: self
                .sources
                .iter()
                .map(|s| wire::AgentSource {
                    fetch_error: s.fetch_error.clone(),
                    fetched: s.fetched,
                    markdown_content: s.markdown_content.clone(),
                    title: s.title.clone(),
                    url: s.url.clone(),
                })
                .collect(),
            steps: self
                .steps
                .iter()
                .map(|s| wire::AgentStep {
                    action: match s.action {
                        StepAction::Plan => ferret_core::AgentStepAction::Plan,
                        StepAction::Search => ferret_core::AgentStepAction::Search,
                        StepAction::Fetch => ferret_core::AgentStepAction::Fetch,
                        StepAction::Extract => ferret_core::AgentStepAction::Extract,
                        StepAction::Synthesize => ferret_core::AgentStepAction::Synthesize,
                    },
                    detail: s.detail.clone(),
                    time_ms: s.time_ms,
                })
                .collect(),
            total_time_ms: self.total_time_ms,
            warning: self.warning.clone(),
        }
    }
}

/// A run that could not start. Rendered as the stage envelope every tool uses.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentRefusal {
    pub code: ErrorCode,
    pub reason: String,
    pub hint: Option<String>,
}

impl AgentRefusal {
    fn new(code: ErrorCode, reason: impl Into<String>) -> Self {
        Self {
            code,
            reason: reason.into(),
            hint: None,
        }
    }

    fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn to_error(&self) -> ToolError {
        let mut err = ToolError::new(self.code, Stage::Agent, self.reason.clone());
        err.hint = self.hint.clone();
        err
    }
}

/// Check a request before anything is fetched.
///
/// The limits are the reference's, and they are refusals rather than clamps: a caller who asks for
/// 500 pages wants to know it did not get them, not to receive three and infer it.
pub fn validate(request: &AgentRequest, config: &Config) -> Result<(), AgentRefusal> {
    if request.prompt.trim().is_empty() {
        return Err(AgentRefusal::new(
            ErrorCode::InvalidInput,
            "prompt is required and must be a non-empty string",
        ));
    }

    if let Some(max_pages) = request.max_pages {
        if max_pages < 1 {
            return Err(AgentRefusal::new(
                ErrorCode::InvalidInput,
                "max_pages must be a positive number",
            ));
        }
        if max_pages > MAX_PAGES_LIMIT {
            return Err(AgentRefusal::new(
                ErrorCode::InvalidInput,
                format!("max_pages must be at most {MAX_PAGES_LIMIT}"),
            ));
        }
    }

    if let Some(max_time_ms) = request.max_time_ms {
        if max_time_ms < 1 {
            return Err(AgentRefusal::new(
                ErrorCode::InvalidInput,
                "max_time_ms must be a positive number",
            ));
        }
        if max_time_ms > MAX_TIME_LIMIT_MS {
            return Err(AgentRefusal::new(
                ErrorCode::InvalidInput,
                format!("max_time_ms must be at most {MAX_TIME_LIMIT_MS}"),
            ));
        }
    }

    for url in &request.urls {
        if url::Url::parse(url).is_err() {
            return Err(AgentRefusal::new(
                ErrorCode::InvalidInput,
                format!("Invalid url in urls array: \"{url}\""),
            ));
        }
        // The same guard `fetch` applies, with the same policy: loopback is allowed (the local-dev
        // promise), cloud metadata is not, and a private LAN address needs the config opt-in.
        if let Ssrf::Refused(refusal) = guard_fetch_url(url, "url", config.fetch_allow_private) {
            return Err(AgentRefusal::new(
                ErrorCode::InvalidInput,
                format!("url blocked by SSRF guard: {url} ({})", refusal.reason),
            )
            .with_hint(refusal.hint));
        }
    }

    if let Some(format) = &request.citation_format
        && format != "numbered"
    {
        return Err(AgentRefusal::new(
            ErrorCode::InvalidInput,
            format!(
                "citation_format \"{format}\" is not implemented in this build — only \"numbered\" \
                 is, and rendering one style under another name would misreport which"
            ),
        ));
    }

    if let Some(schema) = &request.schema
        && !schema.is_object()
    {
        return Err(AgentRefusal::new(
            ErrorCode::InvalidInput,
            "schema must be a JSON object",
        ));
    }

    Ok(())
}

/// Run one request end to end: pipeline, then evidence, then the token envelope.
pub async fn run(request: &AgentRequest, search: &SearchService, fetcher: &Fetcher) -> AgentOutput {
    let started = Instant::now();

    let pipeline = pipeline::run(
        &request.prompt,
        &request.urls,
        request.max_pages,
        request.max_time_ms,
        request.schema.as_ref(),
        search,
        fetcher,
    )
    .await;

    let mut out = AgentOutput {
        result: pipeline.result,
        sources: pipeline.sources,
        pages_fetched: pipeline.pages_fetched,
        steps: pipeline.steps,
        total_time_ms: pipeline.total_time_ms,
        response_time_ms: 0,
        sampling_supported: false,
        warning: pipeline.warning,
        evidence: Vec::new(),
    };

    // Evidence is built from the full markdown, before any body is cleared: an excerpt taken from
    // an emptied source would be empty evidence with a plausible citation id.
    evidence::attach(&mut out, request);
    out.response_time_ms = started.elapsed().as_millis() as u64;
    if let Some(budget) = request.max_tokens_out {
        evidence::enforce_envelope(&mut out, budget);
    }
    out
}

/// Convenience: plan and run with default budgets, for a caller that only has a prompt.
pub async fn run_prompt(prompt: &str, search: &SearchService, fetcher: &Fetcher) -> AgentOutput {
    run(
        &AgentRequest {
            prompt: prompt.to_string(),
            ..AgentRequest::default()
        },
        search,
        fetcher,
    )
    .await
}

/// Build a fetcher from the config, with the same settings every other tool uses.
pub fn build_fetcher(http: ferret_http::HttpClient, config: &Config) -> Fetcher {
    Fetcher::new(http, config)
}

/// One fetch, for callers that need a page and not an agent.
pub async fn fetch_one(fetcher: &Fetcher, url: &str) -> Option<String> {
    let outcome = fetcher.fetch(url, &FetchRequest::default()).await;
    outcome.raw_html.or(Some(outcome.payload.markdown))
}
