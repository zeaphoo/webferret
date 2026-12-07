//! Markdown text operations that both a tool and its callers need: headings, one section, and a
//! character-budget cut that prefers a boundary.
//!
//! `docs/spec/fetch-view.md` is the written form. Nothing here counts tokens — token budgets live
//! in [`crate::tokens`] — and nothing here parses HTML.

use crate::tokens::TRUNC_MARKER;

/// One ATX heading in a markdown document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// 1..=6, the number of leading `#`.
    pub level: usize,
    pub text: String,
    /// Zero-based line index.
    pub line_index: usize,
}

/// Every ATX heading, in document order.
pub fn parse_headings(markdown: &str) -> Vec<Heading> {
    markdown
        .lines()
        .enumerate()
        .filter_map(|(line_index, line)| {
            let hashes = line.chars().take_while(|c| *c == '#').count();
            if !(1..=6).contains(&hashes) {
                return None;
            }
            let rest = line[hashes..].strip_prefix(' ')?;
            let text = rest.trim();
            if text.is_empty() {
                return None;
            }
            Some(Heading {
                level: hashes,
                text: text.to_string(),
                line_index,
            })
        })
        .collect()
}

/// The section under one heading, including the heading line, up to the next heading of equal or
/// higher level.
///
/// Matching is exact (case-insensitive) first, then substring, in both cases over the whole
/// heading text. `index` selects among the matches in document order; an out-of-range index is a
/// miss. `None` means "the page has no such section", which a caller must report rather than
/// serving the whole page as if it were the section.
pub fn extract_section(markdown: &str, section: &str, index: usize) -> Option<String> {
    let lines: Vec<&str> = markdown.split('\n').collect();
    let headings = parse_headings(markdown);
    if headings.is_empty() {
        return None;
    }
    let wanted = section.trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }

    let exact: Vec<usize> = headings
        .iter()
        .enumerate()
        .filter(|(_, h)| h.text.to_lowercase() == wanted)
        .map(|(i, _)| i)
        .collect();
    let chosen = match exact.get(index) {
        Some(index) => *index,
        None => headings
            .iter()
            .enumerate()
            .filter(|(_, h)| h.text.to_lowercase().contains(&wanted))
            .map(|(i, _)| i)
            .nth(index)?,
    };

    let heading = &headings[chosen];
    let end = headings
        .iter()
        .skip(chosen + 1)
        .find(|h| h.level <= heading.level)
        .map(|h| h.line_index)
        .unwrap_or(lines.len());
    Some(lines[heading.line_index..end].join("\n"))
}

/// Cut text to at most `max_chars`, preferring a paragraph or heading boundary in the last 30% of
/// the head.
///
/// A boundary earlier than that loses to a hard cut: tidiness is not worth most of the content the
/// caller asked for. The marker is part of the answer and counts against the budget the same way
/// [`crate::tokens::truncate_by_tokens`] does.
pub fn smart_truncate(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return TRUNC_MARKER.trim().to_string();
    }
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let head: String = text.chars().take(max_chars).collect();
    let threshold = (max_chars as f64) * 0.7;
    let boundary = head
        .rfind("\n\n")
        .into_iter()
        .chain(head.rfind("\n#"))
        .map(|at| (at, head[..at].chars().count()))
        .filter(|(_, chars)| (*chars as f64) > threshold)
        .max_by_key(|(_, chars)| *chars)
        .map(|(at, _)| at);
    match boundary {
        Some(at) => format!("{}{TRUNC_MARKER}", &head[..at]),
        None => format!("{head}{TRUNC_MARKER}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "\
# Guide

intro prose that is long enough to stand on its own here.

## Install

install prose.

### Linux

linux detail.

## Usage

usage prose.

## Install

second install section.";

    #[test]
    fn headings_carry_level_text_and_line() {
        let headings = parse_headings(DOC);
        assert_eq!(headings[0].text, "Guide");
        assert_eq!(headings[0].level, 1);
        assert_eq!(headings[0].line_index, 0);
        assert_eq!(headings[2].text, "Linux");
        assert_eq!(headings[2].level, 3);
        assert!(parse_headings("#nospace\n####### seven").is_empty());
    }

    #[test]
    fn a_section_ends_at_the_next_equal_or_higher_heading() {
        let install = extract_section(DOC, "install", 0).expect("the first Install section");
        assert!(install.starts_with("## Install"));
        assert!(install.contains("### Linux"), "{install}");
        assert!(!install.contains("## Usage"), "{install}");
        // An exact match wins over a substring one; `Install` is exact.
        assert_eq!(
            extract_section(DOC, "install", 1).as_deref(),
            Some("## Install\n\nsecond install section.")
        );
    }

    #[test]
    fn a_section_can_be_found_by_substring_and_is_case_insensitive() {
        let section = extract_section(DOC, "LINUX", 0).expect("Linux by substring");
        // The slice runs to the next heading line, so the blank line before it is part of the
        // section — the same slice the reference takes.
        assert_eq!(section, "### Linux\n\nlinux detail.\n");
    }

    #[test]
    fn a_missing_section_is_none_not_the_whole_page() {
        assert_eq!(extract_section(DOC, "Deploy", 0), None);
        assert_eq!(extract_section(DOC, "Install", 5), None);
        assert_eq!(extract_section("no headings here", "Install", 0), None);
        assert_eq!(extract_section(DOC, "  ", 0), None);
    }

    #[test]
    fn a_cut_prefers_a_boundary_in_the_last_third() {
        let text = format!("{}\n\n{}", "a".repeat(60), "b".repeat(50));
        let cut = smart_truncate(&text, 80);
        assert!(cut.starts_with(&"a".repeat(60)), "{cut}");
        assert!(cut.ends_with("[... content truncated]"), "{cut}");
        assert!(
            !cut.contains("bbbbbbbbbbbbb"),
            "a boundary near the end is taken: {cut}"
        );
    }

    #[test]
    fn a_boundary_in_the_first_third_loses_to_a_hard_cut() {
        let text = format!("{}\n\n{}", "a".repeat(10), "b".repeat(200));
        let cut = smart_truncate(&text, 60);
        assert!(cut.starts_with(&"a".repeat(10)), "{cut}");
        assert!(cut.contains("bbbb"), "the head is kept: {cut}");
    }

    #[test]
    fn short_text_and_a_zero_budget() {
        assert_eq!(smart_truncate("short", 100), "short");
        assert_eq!(smart_truncate("anything", 0), "[... content truncated]");
    }
}
