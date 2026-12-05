//! `research`: a question in, a cited brief out.
//!
//! Transcribed from the reference's `tools/research.ts` — the input validation, the error
//! envelope and the budgets. The pipeline itself is [`pipeline`].
//!
//! # What this build does not have, said first
//!
//! The reference's report has three rungs: MCP host sampling (an LLM on the client side), a
//! local model, and a deterministic brief. This build has **none of the first two**, so the
//! report is always the third — which is exactly what the reference produces for every client
//! that does not implement MCP sampling. The wire says so: `sampling_supported` is `false`, and
//! the report's own first line calls itself a Research Brief rather than an answer.

use ferret_config::Config;
use ferret_fetch::Fetcher;
use ferret_search::orchestrator::SearchService;

pub mod brief;
pub mod decompose;
pub mod pipeline;
pub mod rank;
pub mod render;
pub mod validation;

pub use decompose::Depth;
pub use pipeline::{Citation, EvidenceItem, ResearchOutput, ResearchSource};

/// The reference's cap on `max_sources`.
pub const MAX_SOURCES_LIMIT: usize = 50;

/// What the caller asked for.
#[derive(Debug, Clone, Default)]
pub struct ResearchRequest {
    pub question: String,
    pub depth: Option<String>,
    pub max_sources: Option<usize>,
    pub include_domains: Vec<String>,
    pub exclude_domains: Vec<String>,
    pub max_tokens_out: Option<usize>,
    pub include_full_markdown: bool,
}

/// A refusal, in the reference's `{error, error_reason, stage}` shape.
#[derive(Debug, Clone, PartialEq)]
pub struct ResearchRefusal {
    pub code: &'static str,
    pub reason: String,
    pub stage: &'static str,
}

impl ResearchRefusal {
    fn invalid(reason: impl Into<String>) -> Self {
        Self {
            code: "invalid_input",
            reason: reason.into(),
            stage: "research",
        }
    }
}

/// Check the request before spending anything on it.
pub fn validate(request: &ResearchRequest) -> Result<Depth, ResearchRefusal> {
    if request.question.trim().is_empty() {
        return Err(ResearchRefusal::invalid(
            "question is required and must be a non-empty string",
        ));
    }
    let depth = match request.depth.as_deref() {
        None => Depth::Standard,
        Some(raw) => Depth::parse(raw).ok_or_else(|| {
            ResearchRefusal::invalid(format!(
                "depth must be one of: quick, standard, comprehensive. Got: \"{raw}\""
            ))
        })?,
    };
    if let Some(max_sources) = request.max_sources {
        if max_sources < 1 {
            return Err(ResearchRefusal::invalid(
                "max_sources must be a positive number",
            ));
        }
        if max_sources > MAX_SOURCES_LIMIT {
            return Err(ResearchRefusal::invalid(format!(
                "max_sources must be at most {MAX_SOURCES_LIMIT}"
            )));
        }
    }
    Ok(depth)
}

/// Run one research call.
pub async fn run(
    request: &ResearchRequest,
    search: &SearchService,
    fetcher: &Fetcher,
    config: &Config,
) -> Result<ResearchOutput, ResearchRefusal> {
    let depth = validate(request)?;
    let mut output = pipeline::run(
        request.question.trim(),
        depth,
        request.max_sources,
        &request.include_domains,
        &request.exclude_domains,
        search,
        fetcher,
    )
    .await;

    // Evidence is built from the bodies, so it runs before they are dropped.
    let evidence = pipeline::build_evidence(
        request.question.trim(),
        &output.sources,
        request.max_tokens_out,
    );

    // The report text is budgeted regardless of what the sources did.
    if let Some(budget) = request.max_tokens_out {
        output.report = ferret_core::tokens::truncate_by_tokens(&output.report, budget);
    }

    // Bodies are dropped unless the caller asked for them: a research answer is the brief, and
    // twenty full pages is a token bill nobody asked for.
    if !request.include_full_markdown {
        for source in &mut output.sources {
            source.markdown.clear();
        }
    } else if let Some(budget) = request.max_tokens_out {
        ferret_core::tokens::apply_aggregate_markdown_budget(
            &mut output.sources,
            |source| source.markdown.clone(),
            |source, body| source.markdown = body,
            budget,
        );
    }

    let _ = config;
    output.evidence = evidence;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(question: &str) -> ResearchRequest {
        ResearchRequest {
            question: question.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn an_empty_question_is_refused() {
        let refusal = validate(&request("   ")).unwrap_err();
        assert_eq!(refusal.code, "invalid_input");
        assert_eq!(
            refusal.reason,
            "question is required and must be a non-empty string"
        );
    }

    #[test]
    fn an_unknown_depth_names_the_three_that_exist() {
        let refusal = validate(&ResearchRequest {
            depth: Some("deep".to_string()),
            ..request("what is rust")
        })
        .unwrap_err();
        assert_eq!(
            refusal.reason,
            "depth must be one of: quick, standard, comprehensive. Got: \"deep\""
        );
    }

    #[test]
    fn the_source_cap_is_refused_rather_than_clamped() {
        let refusal = validate(&ResearchRequest {
            max_sources: Some(500),
            ..request("what is rust")
        })
        .unwrap_err();
        assert_eq!(refusal.reason, "max_sources must be at most 50");
        let refusal = validate(&ResearchRequest {
            max_sources: Some(0),
            ..request("what is rust")
        })
        .unwrap_err();
        assert_eq!(refusal.reason, "max_sources must be a positive number");
    }

    #[test]
    fn the_default_depth_is_standard() {
        assert_eq!(validate(&request("what is rust")).unwrap(), Depth::Standard);
    }
}
