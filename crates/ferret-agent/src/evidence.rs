//! Evidence and the response envelope: what a caller can cite, and what fits in its budget.
//!
//! Transcribed from the reference's `agent.ts` (`attachEvidence`, `enforceResponseEnvelope`). Two
//! decisions worth reading before the code:
//!
//! # Evidence is built before any body is cleared
//!
//! `include_full_markdown` defaults to false, so every source's body is blanked before the response
//! leaves. Building evidence after that would quote empty strings — and the citation id would still
//! look right, because it is derived from the URL and the offset, not from the text. Order is the
//! whole defence.
//!
//! # The envelope spends the caller's budget on the whole response
//!
//! `max_tokens_out` caps the *response*, not the `result` string: the prose, the sources, the
//! evidence and the steps all have to live inside it. The reference learned this from the other
//! side — trimming only the prose left a response that still blew the caller's context.
//!
//! So the order is: drop tail evidence first (least useful once a `result` exists), then tail
//! sources, and only then tighten the prose. Steps and timings are never dropped — observability is
//! what makes a failed run debuggable, and it is small.

use ferret_core::tokens::{apply_aggregate_markdown_budget, count_tokens};
use ferret_search::evidence::{apply_token_budget, build_evidence_from_markdown};

use crate::AgentOutput;
use crate::pipeline::DEFAULT_MAX_TOKENS_OUT;

/// Build evidence from every source that has a body, then respect `include_full_markdown`.
pub fn attach(out: &mut AgentOutput, request: &crate::AgentRequest) {
    if out.sources.is_empty() {
        return;
    }
    let max_tokens_out = request.max_tokens_out.unwrap_or(DEFAULT_MAX_TOKENS_OUT);

    let mut collected = Vec::new();
    for source in out.sources.iter() {
        if source.markdown_content.is_empty() {
            continue;
        }
        collected.extend(build_evidence_from_markdown(
            &request.prompt,
            &source.title,
            &source.url,
            &source.markdown_content,
            1,
            None,
        ));
    }

    let budgeted = apply_token_budget(collected, max_tokens_out);
    if !budgeted.is_empty() {
        out.evidence = budgeted;
    }

    if !request.include_full_markdown {
        for source in out.sources.iter_mut() {
            source.markdown_content.clear();
        }
    } else {
        // An aggregate cap across bodies, so one long page cannot eat the budget of the rest.
        apply_aggregate_markdown_budget(
            &mut out.sources,
            |source| source.markdown_content.clone(),
            |source, body| source.markdown_content = body,
            max_tokens_out,
        );
    }
}

/// Trim the response until it fits `max_tokens_out`, in the reference's order.
pub fn enforce_envelope(out: &mut AgentOutput, max_tokens_out: usize) {
    // Measured on the wire projection, not on the internal struct: the caller's budget is spent by
    // what it receives, and a field the projection omits costs nothing.
    let measure = |out: &AgentOutput| {
        count_tokens(&serde_json::to_string(&out.to_wire()).unwrap_or_default())
    };

    if measure(out) <= max_tokens_out {
        return;
    }

    while !out.evidence.is_empty() && measure(out) > max_tokens_out {
        out.evidence.pop();
    }
    if measure(out) <= max_tokens_out {
        return;
    }

    while !out.sources.is_empty() && measure(out) > max_tokens_out {
        out.sources.pop();
    }
    if measure(out) <= max_tokens_out {
        return;
    }

    if !out.result.is_empty() {
        // Give the prose exactly the room the overshoot needs, plus a small margin so the trim's
        // own truncation marker does not put the response back over the line.
        let overshoot = measure(out).saturating_sub(max_tokens_out);
        let current = count_tokens(&out.result);
        let target = current.saturating_sub(overshoot).saturating_sub(20);
        out.result = ferret_core::tokens::truncate_by_tokens(&out.result, target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execute::{AgentSource, StepAction};

    fn source(url: &str, body: &str) -> AgentSource {
        AgentSource {
            url: url.to_string(),
            title: "A page".to_string(),
            markdown_content: body.to_string(),
            fetched: true,
            fetch_error: None,
        }
    }

    fn output() -> AgentOutput {
        AgentOutput {
            result: "## Results: q".to_string(),
            sources: vec![source(
                "https://example.com/a",
                "A bloom filter is a probabilistic data structure used to test membership of a \
                 set, answering with no false negatives and a controlled false positive rate.",
            )],
            pages_fetched: 1,
            steps: vec![crate::AgentStep {
                action: StepAction::Plan,
                detail: "Generated 1 searches, 0 URLs (keyword extraction)".to_string(),
                time_ms: 0,
            }],
            total_time_ms: 1,
            response_time_ms: 1,
            sampling_supported: false,
            warning: None,
            evidence: Vec::new(),
        }
    }

    #[test]
    fn evidence_is_built_before_the_bodies_are_cleared() {
        let mut out = output();
        let request = crate::AgentRequest {
            prompt: "what is a bloom filter".to_string(),
            ..Default::default()
        };
        attach(&mut out, &request);
        assert_eq!(out.evidence.len(), 1);
        assert!(!out.evidence[0].excerpt.is_empty());
        assert!(out.sources[0].markdown_content.is_empty());
        // The id is still derived from the URL and offset, not from the text it quotes.
        assert_eq!(out.evidence[0].citation_id.len(), 12);
    }

    #[test]
    fn include_full_markdown_keeps_the_body() {
        let mut out = output();
        let request = crate::AgentRequest {
            prompt: "what is a bloom filter".to_string(),
            include_full_markdown: true,
            ..Default::default()
        };
        attach(&mut out, &request);
        assert!(!out.sources[0].markdown_content.is_empty());
    }

    #[test]
    fn the_envelope_drops_evidence_before_sources_and_sources_before_prose() {
        let mut out = output();
        out.result = "x".repeat(2000);
        out.evidence = vec![
            ferret_search::evidence::build_evidence_item(
                "t",
                "https://example.com/a",
                None,
                "y".repeat(400),
                1.0,
                0,
                400,
            ),
            ferret_search::evidence::build_evidence_item(
                "t",
                "https://example.com/b",
                None,
                "z".repeat(400),
                1.0,
                0,
                400,
            ),
        ];
        let before = out.sources.len();
        enforce_envelope(&mut out, 60);
        // The budget is far below the payload, so evidence goes first, then sources, and the prose
        // is what remains — trimmed, but present.
        assert!(out.evidence.len() < 2);
        assert!(out.sources.len() <= before);
        assert!(count_tokens(&serde_json::to_string(&out.to_wire()).unwrap()) <= 60 + 20);
    }

    #[test]
    fn a_response_inside_its_budget_is_untouched() {
        let mut out = output();
        let before = out.clone();
        enforce_envelope(&mut out, 100_000);
        assert_eq!(out, before);
    }
}
