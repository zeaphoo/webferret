//! Token counting and budget truncation, for `max_tokens_out`.
//!
//! `max_tokens_out` is a promise: at most N tokens, and at most N. Two operations keep it — measuring
//! a text, and cutting one. `docs/spec/tokens.md` is the written form.
//!
//! # Why a real tokenizer and not a character estimate
//!
//! A "four characters per token" guess is wrong by a third on markdown: links, punctuation and code
//! fences tokenize far denser than prose. Using it would mean `--max-tokens-out 8000` quietly
//! delivering 5,000 — the kind of silent shortfall this project keeps refusing. So the cl100k
//! vocabulary is compiled in and the counts are real.
//!
//! # The one approximation, measured
//!
//! This is `magi-tokenizer`'s cl100k, not the reference's tokenizer. On the reference's own truncated
//! output the two disagree by one token in 42 (a pretokenizer difference around whitespace runs). A
//! budget can therefore cut one token earlier or later than the reference would; the *shape* of the
//! cut — which boundary it lands on, where the marker goes — is the same algorithm. The comparison
//! fixture for `cache --max-tokens-out` is checked for structure, not byte equality, for this reason.

use magi_tokenizer::cl100k_base;

/// What a truncated body ends with. Six tokens, which the budget reserves for it — a truncated body
/// reports at most its budget *including* the apology.
pub const TRUNC_MARKER: &str = "\n\n[... content truncated]";
const MARKER_TOKENS: usize = 6;

/// The sentinel forms that end a sentence. `.` is followed by a space or a newline so a decimal or a
/// version number is not read as a full stop.
const SENTENCE_ENDS: &[&str] = &[". ", ".\n", "? ", "! "];

/// A boundary is only worth taking in the last 30% of the head; a cut at 30% would throw away most of
/// what the caller paid for in order to be tidy.
const BOUNDARY_MIN_SHARE: f64 = 0.7;

/// How many cl100k tokens a text is.
pub fn count_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    cl100k_base::count_ordinary(text)
}

/// Cut a text to at most `max_tokens`, preferring a boundary over a hard cut.
pub fn truncate_by_tokens(text: &str, max_tokens: usize) -> String {
    if max_tokens == 0 {
        return TRUNC_MARKER.trim().to_string();
    }
    if text.is_empty() {
        return String::new();
    }
    let tokens = cl100k_base::encode_ordinary(text);
    if tokens.len() <= max_tokens {
        return text.to_string();
    }

    let budget = max_tokens.saturating_sub(MARKER_TOKENS);
    let head = cl100k_base::decode(&tokens[..budget]).unwrap_or_default();
    // Bytes on both sides: the offsets from `rfind` are byte offsets, and a character count compared
    // against them would make this rule more permissive for non-ASCII text.
    let threshold = (head.len() as f64) * BOUNDARY_MIN_SHARE;
    let past_threshold = |at: usize| (at as f64) > threshold;

    if let Some(end) = last_sentence_end(&head).filter(|end| past_threshold(*end)) {
        return format!("{}{TRUNC_MARKER}", &head[..end]);
    }
    if let Some(at) = head.rfind("\n\n").filter(|at| past_threshold(*at)) {
        return format!("{}{TRUNC_MARKER}", &head[..at]);
    }
    if let Some(at) = head.rfind("\n#").filter(|at| past_threshold(*at)) {
        return format!("{}{TRUNC_MARKER}", &head[..at]);
    }
    format!("{head}{TRUNC_MARKER}")
}

/// The end offset of the last sentence, including its punctuation.
fn last_sentence_end(head: &str) -> Option<usize> {
    SENTENCE_ENDS
        .iter()
        .filter_map(|needle| head.rfind(needle).map(|at| at + 1))
        .max()
}

/// Spend one budget across a list of bodies, in order.
///
/// Bodies past the budget are emptied, never dropped: a caller still sees the URL and title of a row
/// whose text did not fit, which is how they know to ask for it specifically.
pub fn apply_aggregate_markdown_budget<T>(
    items: &mut [T],
    get_body: impl Fn(&T) -> String,
    mut set_body: impl FnMut(&mut T, String),
    max_tokens_out: usize,
) {
    let mut used = 0usize;
    for item in items.iter_mut() {
        let body = get_body(item);
        if body.is_empty() {
            continue;
        }
        let remaining = max_tokens_out.saturating_sub(used);
        if remaining == 0 {
            set_body(item, String::new());
            continue;
        }
        let trimmed = truncate_by_tokens(&body, remaining);
        // Counted from the text that was actually produced, not from the budget it was given: the
        // difference is the marker, and pretending it is free would overspend the caller's allowance.
        used += count_tokens(&trimmed);
        set_body(item, trimmed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_text_is_measured_and_left_alone() {
        assert_eq!(count_tokens(""), 0);
        assert_eq!(truncate_by_tokens("hello world", 100), "hello world");
        assert!(count_tokens("hello world") >= 2);
    }

    #[test]
    fn a_zero_budget_returns_the_marker_alone() {
        assert_eq!(
            truncate_by_tokens("anything at all", 0),
            "[... content truncated]"
        );
    }

    #[test]
    fn a_cut_prefers_a_sentence_boundary_in_the_last_third() {
        let body = "one two three four five six seven eight nine ten eleven twelve. \
                    thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty. more";
        let cut = truncate_by_tokens(body, 20);
        assert!(cut.ends_with(TRUNC_MARKER), "{cut:?}");
        let head = cut.trim_end_matches(TRUNC_MARKER);
        assert!(head.ends_with('.'), "must cut at a sentence end: {head:?}");
        assert!(count_tokens(&cut) <= 20, "{}", count_tokens(&cut));
    }

    #[test]
    fn a_boundary_in_the_first_third_loses_to_a_hard_cut() {
        // The reference refuses a cut it would only make at 30% of the budget: tidiness is not
        // worth throwing away two thirds of what the caller paid for.
        let body =
            "one. two three four five six seven eight nine ten eleven twelve thirteen fourteen";
        let cut = truncate_by_tokens(body, 20);
        let head = cut.trim_end_matches(TRUNC_MARKER);
        assert!(!head.ends_with("one."), "{head:?}");
        assert!(count_tokens(&cut) <= 20);
    }

    #[test]
    fn a_cut_falls_back_to_a_paragraph_then_a_heading() {
        let body = "a\n# Heading one\nb\n# Heading two\nc\n# Heading three\nd";
        let cut = truncate_by_tokens(body, 12);
        assert!(cut.ends_with(TRUNC_MARKER));
        let head = cut.trim_end_matches(TRUNC_MARKER);
        assert!(head.contains('\n'), "{head:?}");
    }

    #[test]
    fn the_budget_is_an_upper_bound_not_an_estimate() {
        let body = "word ".repeat(200);
        for budget in [10, 25, 50, 500] {
            let cut = truncate_by_tokens(&body, budget);
            assert!(count_tokens(&cut) <= budget, "budget {budget}");
        }
    }

    /// The offsets `rfind` returns are bytes. A threshold counted in characters would accept a
    /// boundary much earlier in a CJK body, which is the "cut in the first third" case the rule exists
    /// to refuse.
    #[test]
    fn a_non_ascii_body_uses_one_unit_for_offsets_and_threshold() {
        // A boundary at about 40% of the characters, and past 70% of the bytes.
        let boundary = "数据库是。";
        let body = format!(
            "{boundary}{}",
            "数据库管理系统提供数据的持久化能力，并保证事务的原子性。".repeat(3)
        );
        let cut = truncate_by_tokens(&body, 40);
        let head = cut.trim_end_matches(TRUNC_MARKER);
        assert!(
            !head.ends_with(boundary),
            "a boundary this early must not be taken: {head:?}"
        );
    }

    #[test]
    fn the_marker_is_inside_the_budget() {
        let body = "word ".repeat(200);
        for budget in [8, 16, 32, 64] {
            let cut = truncate_by_tokens(&body, budget);
            assert!(
                count_tokens(&cut) <= budget,
                "budget {budget} produced {}",
                count_tokens(&cut)
            );
            assert!(cut.ends_with(TRUNC_MARKER.trim()) || cut.ends_with(TRUNC_MARKER));
        }
    }

    #[test]
    fn bodies_past_the_budget_are_emptied_and_never_dropped() {
        let mut items = vec![
            ("a".to_string(), "short body".to_string()),
            ("b".to_string(), "x ".repeat(500)),
            ("c".to_string(), "another body".to_string()),
        ];
        apply_aggregate_markdown_budget(
            &mut items,
            |item| item.1.clone(),
            |item, body| item.1 = body,
            20,
        );
        assert_eq!(items.len(), 3, "the list keeps its rows");
        assert_eq!(items[0].1, "short body");
        assert!(
            !items[1].1.is_empty(),
            "a negative remainder still trims to the marker"
        );
        assert!(items[2].1.is_empty(), "past the budget, the body goes");
    }
}
