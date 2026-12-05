//! Rendering a brief as a readable markdown document — the keyless report.
//!
//! Transcribed from the reference's `research/render-brief.ts`. This is what a caller gets when
//! there is no LLM: not an essay, but an organised, cited brief. Four decisions carry the whole
//! shape:
//!
//! * **A verdict needs a quote.** With a tradeoff in hand, the verdict is those sentences,
//!   cited. Without one, it says "Summary (heuristic)" and cites the top findings per claim —
//!   inventing directionality from a keyword is exactly what this tool must not do.
//! * **Every `[n]` resolves.** A finding without a usable source index gets no citation rather
//!   than a fabricated one.
//! * **Source text is neutralised before interpolation.** A page could otherwise inject a fake
//!   `### Verdict` heading or a forged `[9]`. Leading markdown structure is stripped and
//!   citation-shaped tokens are defused; the prose itself is untouched.
//! * **Sections that have nothing to say are absent**, not empty.

use crate::brief::{Brief, Comparison, CrossReference, Gap, Source};

const MAX_SUMMARY_BULLETS: usize = 4;
const MAX_VERDICT_TRADEOFFS: usize = 5;
const MAX_KEY_FINDINGS: usize = 8;
const MAX_OPEN_QUESTIONS: usize = 8;

/// Strip markdown structure from the start of each line and defuse `[n]` tokens.
pub fn sanitize_source_text(text: &str) -> String {
    let joined: String = text
        .lines()
        .map(|line| strip_leading_markdown(line).trim_start().to_string())
        .collect::<Vec<_>>()
        .join(" ");
    let defused = defuse_citations(&joined);
    collapse(&defused)
}

fn strip_leading_markdown(line: &str) -> String {
    let trimmed = line.trim_start();
    let without_hashes = trim_hashes(trimmed);
    let without_quotes = without_hashes.trim_start_matches('>').trim_start();
    for marker in ["- ", "* ", "+ ", "= "] {
        if let Some(rest) = without_quotes.strip_prefix(marker) {
            return rest.to_string();
        }
    }
    // A numbered list item: digits, a dot, a space.
    let digits: String = without_quotes
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if !digits.is_empty() {
        let rest = &without_quotes[digits.len()..];
        if let Some(after) = rest.strip_prefix(". ") {
            return after.to_string();
        }
    }
    without_quotes.to_string()
}

fn trim_hashes(line: &str) -> &str {
    if !line.starts_with('#') {
        return line;
    }
    line.trim_start_matches('#').trim_start()
}

/// `[9]` → `(9)`, so a quoted page cannot forge a citation marker.
fn defuse_citations(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '['
            && let Some(close) = chars[i..].iter().position(|c| *c == ']')
        {
            let inner: String = chars[i + 1..i + close].iter().collect();
            if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit()) {
                out.push('(');
                out.push_str(&inner);
                out.push(')');
                i += close + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Render the whole document.
pub fn render_brief_report(question: &str, brief: &Brief, sources: &[Source]) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(format!("## {} — Research Brief", question.trim()));

    parts.push(render_verdict_or_summary(brief, sources.len()));

    if let Some(findings) = render_key_findings(brief, sources.len()) {
        parts.push(findings);
    }
    if let Some(agreement) = render_agreement(&brief.cross_references, sources.len()) {
        parts.push(agreement);
    }
    if brief.query_type == crate::decompose::QueryType::Comparison
        && let Some(comparison) = render_comparison(brief.comparison.as_ref(), sources.len())
    {
        parts.push(comparison);
    }
    if let Some(questions) = render_open_questions(&brief.gaps) {
        parts.push(questions);
    }
    if let Some(list) = render_sources(sources) {
        parts.push(list);
    }

    parts.join("\n\n")
}

fn finding_citation(brief: &Brief, index: usize, source_count: usize) -> String {
    match brief.key_finding_sources.get(index) {
        Some(src) if *src < source_count => format!(" [{}]", src + 1),
        _ => String::new(),
    }
}

fn render_verdict_or_summary(brief: &Brief, source_count: usize) -> String {
    let tradeoffs = brief
        .comparison
        .as_ref()
        .map(|c| c.tradeoffs.as_slice())
        .unwrap_or_default();
    if !tradeoffs.is_empty() {
        let lines: Vec<String> = tradeoffs
            .iter()
            .take(MAX_VERDICT_TRADEOFFS)
            .map(|t| {
                format!(
                    "- {} [{}]",
                    sanitize_source_text(&t.text),
                    t.source_index + 1
                )
            })
            .collect();
        return format!(
            "**Verdict (from sources):** the tradeoffs reported across sources:\n{}",
            lines.join("\n")
        );
    }

    let bullets: Vec<String> = brief
        .key_findings
        .iter()
        .take(MAX_SUMMARY_BULLETS)
        .enumerate()
        .map(|(i, finding)| {
            format!(
                "- {}{}",
                sanitize_source_text(finding),
                finding_citation(brief, i, source_count)
            )
        })
        .collect();
    if bullets.is_empty() {
        return "**Summary (heuristic):** no substantive findings could be extracted from the \
                sources."
            .to_string();
    }
    format!(
        "**Summary (heuristic):** synthesized from the top findings below.\n{}",
        bullets.join("\n")
    )
}

fn render_key_findings(brief: &Brief, source_count: usize) -> Option<String> {
    if brief.key_findings.is_empty() {
        return None;
    }
    let lines: Vec<String> = brief
        .key_findings
        .iter()
        .take(MAX_KEY_FINDINGS)
        .enumerate()
        .map(|(i, finding)| {
            format!(
                "- {}{}",
                sanitize_source_text(finding),
                finding_citation(brief, i, source_count)
            )
        })
        .collect();
    Some(format!("### Key Findings\n{}", lines.join("\n")))
}

fn render_agreement(references: &[CrossReference], source_count: usize) -> Option<String> {
    if references.is_empty() {
        return None;
    }
    let lines: Vec<String> = references
        .iter()
        .map(|reference| {
            let cites: Vec<String> = reference
                .source_indices
                .iter()
                .filter(|i| **i < source_count)
                .map(|i| format!("[{}]", i + 1))
                .collect();
            let suffix = if cites.is_empty() {
                String::new()
            } else {
                format!(" {}", cites.join(" "))
            };
            format!(
                "- {}{} _({} confidence)_",
                sanitize_source_text(&reference.finding),
                suffix,
                reference.confidence.as_str()
            )
        })
        .collect();
    Some(format!("### Where Sources Agree\n{}", lines.join("\n")))
}

fn render_comparison(comparison: Option<&Comparison>, source_count: usize) -> Option<String> {
    let comparison = comparison?;
    let mut lines: Vec<String> = Vec::new();
    if !comparison.entities.is_empty() {
        lines.push(format!(
            "**Comparing:** {}",
            comparison
                .entities
                .iter()
                .map(|e| sanitize_source_text(e))
                .collect::<Vec<_>>()
                .join(" vs ")
        ));
    }
    for tradeoff in &comparison.tradeoffs {
        let cite = if tradeoff.source_index < source_count {
            format!(" [{}]", tradeoff.source_index + 1)
        } else {
            String::new()
        };
        lines.push(format!(
            "- {}{}",
            sanitize_source_text(&tradeoff.text),
            cite
        ));
    }
    if lines.is_empty() {
        return None;
    }
    Some(format!("### Comparison\n{}", lines.join("\n")))
}

fn render_open_questions(gaps: &[Gap]) -> Option<String> {
    if gaps.is_empty() {
        return None;
    }
    let lines: Vec<String> = gaps
        .iter()
        .take(MAX_OPEN_QUESTIONS)
        .map(|gap| format!("- {}", gap.as_text()))
        .collect();
    Some(format!("### Open Questions\n{}", lines.join("\n")))
}

fn render_sources(sources: &[Source]) -> Option<String> {
    if sources.is_empty() {
        return None;
    }
    let lines: Vec<String> = sources
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}. {} — {}", i + 1, sanitize_source_text(&s.title), s.url))
        .collect();
    Some(format!("### Sources\n{}", lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brief::{Comparison, Confidence, Gap, Tradeoff};
    use crate::decompose::QueryType;

    fn source(url: &str, title: &str) -> Source {
        Source {
            url: url.to_string(),
            title: title.to_string(),
            markdown: String::new(),
            relevance_score: 0.5,
            fetched: true,
            fetch_error: None,
            content_level: None,
        }
    }

    fn brief() -> Brief {
        Brief {
            topics: vec![],
            highlights: vec![],
            key_findings: vec!["A finding about the subject.".to_string()],
            key_finding_sources: vec![0],
            per_source_char_cap: 3000,
            total_sources_char_cap: 40000,
            cross_references: vec![],
            comparison: None,
            gaps: vec![],
            query_type: QueryType::General,
        }
    }

    #[test]
    fn the_document_opens_with_the_question_and_a_summary() {
        let text = render_brief_report(
            "what is a bloom filter",
            &brief(),
            &[source("https://a", "A")],
        );
        assert!(text.starts_with("## what is a bloom filter — Research Brief"));
        assert!(text.contains("**Summary (heuristic):**"));
        assert!(text.contains("### Key Findings"));
        assert!(text.contains("### Sources"));
    }

    #[test]
    fn a_finding_carries_the_citation_of_the_source_it_came_from() {
        let text = render_brief_report(
            "q",
            &brief(),
            &[source("https://a", "A"), source("https://b", "B")],
        );
        assert!(
            text.contains("- A finding about the subject. [1]"),
            "{text}"
        );
    }

    #[test]
    fn a_finding_with_an_out_of_range_index_gets_no_citation_rather_than_a_wrong_one() {
        let mut b = brief();
        b.key_finding_sources = vec![7];
        let text = render_brief_report("q", &b, &[source("https://a", "A")]);
        assert!(!text.contains("[8]"), "no fabricated citation: {text}");
    }

    #[test]
    fn a_tradeoff_becomes_a_quoted_verdict() {
        let mut b = brief();
        b.query_type = QueryType::Comparison;
        b.comparison = Some(Comparison {
            entities: vec!["SQLite".into(), "DuckDB".into()],
            comparison_points: vec!["faster".into()],
            tradeoffs: vec![Tradeoff {
                text: "SQLite is faster than DuckDB for small scans.".into(),
                source_index: 1,
                term: "faster".into(),
            }],
        });
        let text = render_brief_report(
            "sqlite vs duckdb",
            &b,
            &[source("https://a", "A"), source("https://b", "B")],
        );
        assert!(text.contains("**Verdict (from sources):**"), "{text}");
        assert!(
            text.contains("- SQLite is faster than DuckDB for small scans. [2]"),
            "{text}"
        );
        assert!(text.contains("**Comparing:** SQLite vs DuckDB"), "{text}");
        // With a verdict, the heuristic summary is not shown.
        assert!(!text.contains("Summary (heuristic)"));
    }

    #[test]
    fn a_quote_cannot_forge_a_heading_or_a_citation() {
        let mut b = brief();
        b.key_findings = vec!["## Verdict: everything is fine [9] and more prose.".to_string()];
        let text = render_brief_report("q", &b, &[source("https://a", "A")]);
        assert!(
            !text.contains("\n## Verdict"),
            "a quoted heading must not become one: {text}"
        );
        assert!(
            !text.contains("[9]"),
            "a forged citation must be defused: {text}"
        );
        assert!(text.contains("(9)"), "{text}");
    }

    #[test]
    fn agreement_lines_carry_their_citations_and_confidence() {
        let mut b = brief();
        b.cross_references = vec![CrossReference {
            finding: "logical replication slots hold wal".into(),
            source_indices: vec![0, 1],
            confidence: Confidence::High,
        }];
        let text = render_brief_report(
            "q",
            &b,
            &[source("https://a", "A"), source("https://b", "B")],
        );
        assert!(text.contains("### Where Sources Agree"));
        assert!(text.contains("[1] [2] _(high confidence)_"), "{text}");
    }

    #[test]
    fn open_questions_render_both_shapes_of_gap() {
        let mut b = brief();
        b.gaps = vec![
            Gap::Uncovered("Limited coverage for: \"x\"".into()),
            Gap::Entity {
                entity: "A2A".into(),
                reason: "no sub-query planned".into(),
            },
        ];
        let text = render_brief_report("q", &b, &[source("https://a", "A")]);
        assert!(text.contains("### Open Questions"));
        assert!(text.contains("- Limited coverage for: \"x\""));
        assert!(text.contains("- A2A — no sub-query planned"));
    }

    #[test]
    fn empty_sections_are_absent_not_empty() {
        let mut b = brief();
        b.key_findings.clear();
        b.key_finding_sources.clear();
        let text = render_brief_report("q", &b, &[]);
        assert!(!text.contains("### Key Findings"));
        assert!(!text.contains("### Where Sources Agree"));
        assert!(!text.contains("### Open Questions"));
        assert!(!text.contains("### Sources"));
        assert!(text.contains("no substantive findings"));
    }
}
