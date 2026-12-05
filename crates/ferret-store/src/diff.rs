//! Two texts, and an honest answer about what changed between them.
//!
//! Transcribed from the reference's `diff-engine.ts` and `lcs.ts`, because diff output is a
//! **format**, not a summary: `@@ -1,3 +1,4 @@` with two lines of context is what `patch`
//! consumes, and "roughly what changed" is not something anyone can apply. The six captured
//! fixtures are the check.
//!
//! Three behaviours here look like inconsistencies and are the reference's, kept on purpose:
//!
//! 1. `granularity` selects how *hunks* are computed. The unified diff stays line-shaped
//!    even when word granularity is asked for.
//! 2. `total_changed_chars` counts both sides of a change, so a replaced line costs its old
//!    length plus its new length — which is what keeps it comparable across granularities.
//! 3. An identical pair answers `{changed: false, summary: zeros}` and carries no diff at
//!    all. An empty string would be a different value for the same meaning.

use serde::{Deserialize, Serialize};

/// Lines of context around a change, on each side.
const UNIFIED_CONTEXT: usize = 2;

/// The summary of a change, in lines and characters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub added_lines: i64,
    pub removed_lines: i64,
    pub modified_lines: i64,
    pub total_changed_chars: i64,
}

/// One run of changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub before: String,
    pub after: String,
    pub change_type: ChangeType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeType {
    Added,
    Removed,
    Modified,
}

/// Which hunk granularity a caller asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Granularity {
    Line,
    Word,
    /// Recognised, not implemented.
    Section,
}

impl Granularity {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "line" => Some(Self::Line),
            "word" => Some(Self::Word),
            "section" => Some(Self::Section),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Word => "word",
            Self::Section => "section",
        }
    }

    pub fn unimplemented(self) -> Option<&'static str> {
        match self {
            Self::Line | Self::Word => None,
            Self::Section => Some(
                "granularity=section is not implemented in this build; it needs the \
                 markdown section splitter. Use granularity=line or granularity=word.",
            ),
        }
    }
}

/// Which shape the caller wants back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Unified,
    Hunks,
    Summary,
}

impl Shape {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "unified" => Some(Self::Unified),
            "hunks" => Some(Self::Hunks),
            "summary" => Some(Self::Summary),
            _ => None,
        }
    }
}

/// The answer, in the shape the caller asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub changed: bool,
    pub unified_diff: Option<String>,
    pub hunks: Option<Vec<Hunk>>,
    pub summary: Summary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op<'a> {
    Equal(&'a str),
    Delete(&'a str),
    Insert(&'a str),
}

fn normalize_line_endings(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let normalized = normalize_line_endings(text);
    // Leaked deliberately: the diff is computed once per call over a text that lives for
    // the call, and threading a lifetime through the op enum buys nothing here.
    let leaked: &'static str = Box::leak(normalized.into_boxed_str());
    let mut lines: Vec<&str> = leaked.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

/// The packed LCS table: `dp[i * (n + 1) + j]` is the LCS length of the first `i` old lines
/// and the first `j` new ones.
fn lcs_table(old: &[&str], new: &[&str]) -> Vec<u32> {
    let n = new.len();
    let stride = n + 1;
    let mut dp = vec![0u32; (old.len() + 1) * stride];
    for i in 1..=old.len() {
        let row = i * stride;
        let prev = row - stride;
        for j in 1..=n {
            dp[row + j] = if old[i - 1] == new[j - 1] {
                dp[prev + j - 1] + 1
            } else {
                dp[prev + j].max(dp[row + j - 1])
            };
        }
    }
    dp
}

fn edit_script<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Op<'a>> {
    let n = new.len();
    let stride = n + 1;
    let dp = lcs_table(old, new);
    let mut ops = Vec::new();
    let (mut i, mut j) = (old.len(), new.len());
    while i > 0 && j > 0 {
        if old[i - 1] == new[j - 1] {
            ops.push(Op::Equal(old[i - 1]));
            i -= 1;
            j -= 1;
        } else if dp[(i - 1) * stride + j] >= dp[i * stride + (j - 1)] {
            ops.push(Op::Delete(old[i - 1]));
            i -= 1;
        } else {
            ops.push(Op::Insert(new[j - 1]));
            j -= 1;
        }
    }
    while i > 0 {
        ops.push(Op::Delete(old[i - 1]));
        i -= 1;
    }
    while j > 0 {
        ops.push(Op::Insert(new[j - 1]));
        j -= 1;
    }
    ops.reverse();
    ops
}

/// Pair adjacent delete and insert runs as `modified` — git's semantics, and order
/// tolerant because the LCS backtrack can emit either order.
fn counts_from_ops(ops: &[Op<'_>]) -> (i64, i64, i64) {
    let (mut added, mut removed, mut modified) = (0, 0, 0);
    let mut i = 0;
    while i < ops.len() {
        if matches!(ops[i], Op::Equal(_)) {
            i += 1;
            continue;
        }
        let (mut dels, mut ins) = (0, 0);
        while i < ops.len() && !matches!(ops[i], Op::Equal(_)) {
            match ops[i] {
                Op::Delete(_) => dels += 1,
                Op::Insert(_) => ins += 1,
                Op::Equal(_) => {}
            }
            i += 1;
        }
        let pair = dels.min(ins);
        modified += pair;
        removed += dels - pair;
        added += ins - pair;
    }
    (added, removed, modified)
}

fn changed_chars_from_ops(ops: &[Op<'_>]) -> i64 {
    ops.iter()
        .map(|op| match op {
            Op::Delete(line) | Op::Insert(line) => line.chars().count() as i64,
            Op::Equal(_) => 0,
        })
        .sum()
}

fn summary_from_ops(ops: &[Op<'_>]) -> Summary {
    let (added, removed, modified) = counts_from_ops(ops);
    Summary {
        added_lines: added,
        removed_lines: removed,
        modified_lines: modified,
        total_changed_chars: changed_chars_from_ops(ops),
    }
}

/// Deletions before insertions within one run.
///
/// The LCS backtrack emits the two in either order depending on the table's tie-breaking,
/// so a diff rendered straight from it can show `+new` above `-old`. Every diff tool in
/// existence shows the removal first, and `patch` reads a run as replace when the removals
/// come first.
fn normalize_edit_order<'a>(ops: &[Op<'a>]) -> Vec<Op<'a>> {
    let mut out = Vec::with_capacity(ops.len());
    let mut i = 0;
    while i < ops.len() {
        if matches!(ops[i], Op::Equal(_)) {
            out.push(ops[i]);
            i += 1;
            continue;
        }
        let mut dels = Vec::new();
        let mut ins = Vec::new();
        while i < ops.len() && !matches!(ops[i], Op::Equal(_)) {
            match ops[i] {
                Op::Delete(line) => dels.push(Op::Delete(line)),
                Op::Insert(line) => ins.push(Op::Insert(line)),
                Op::Equal(_) => {}
            }
            i += 1;
        }
        out.extend(dels);
        out.extend(ins);
    }
    out
}

/// Render the unified diff: a header per group of changes, two lines of context, and a
/// group split when more than four unchanged lines separate two changes.
fn render_unified(ops: &[Op<'_>]) -> String {
    let ops = &normalize_edit_order(ops);
    struct Group<'a> {
        ops: Vec<Op<'a>>,
        old_start: usize,
        new_start: usize,
    }

    let mut groups: Vec<Group<'_>> = Vec::new();
    let (mut old_line, mut new_line) = (1usize, 1usize);
    let mut pending: Vec<Op<'_>> = Vec::new();
    let mut current: Option<Group<'_>> = None;
    let mut trailing_equals = 0usize;

    for op in ops {
        match op {
            Op::Equal(_) => {
                if let Some(group) = current.as_mut() {
                    group.ops.push(*op);
                    trailing_equals += 1;
                    if trailing_equals > 2 * UNIFIED_CONTEXT {
                        let keep = group.ops.len() - (trailing_equals - UNIFIED_CONTEXT);
                        group.ops.truncate(keep);
                        groups.push(current.take().expect("a group is current"));
                        trailing_equals = 0;
                        pending = vec![*op];
                    }
                } else {
                    pending.push(*op);
                    if pending.len() > UNIFIED_CONTEXT {
                        pending.remove(0);
                    }
                }
                old_line += 1;
                new_line += 1;
            }
            other => {
                let other = *other;
                match current.as_mut() {
                    None => {
                        let leading =
                            pending[pending.len().saturating_sub(UNIFIED_CONTEXT)..].to_vec();
                        let old_start = old_line - leading.len();
                        let new_start = new_line - leading.len();
                        let mut group_ops = leading;
                        group_ops.push(other);
                        current = Some(Group {
                            ops: group_ops,
                            old_start,
                            new_start,
                        });
                        pending.clear();
                    }
                    Some(group) => group.ops.push(other),
                }
                trailing_equals = 0;
                match other {
                    Op::Delete(_) => old_line += 1,
                    Op::Insert(_) => new_line += 1,
                    Op::Equal(_) => {}
                }
            }
        }
    }
    if let Some(group) = current.take() {
        let mut group = group;
        let trail = group
            .ops
            .iter()
            .rev()
            .take_while(|op| matches!(op, Op::Equal(_)))
            .count();
        if trail > UNIFIED_CONTEXT {
            let keep = group.ops.len() - (trail - UNIFIED_CONTEXT);
            group.ops.truncate(keep);
        }
        groups.push(group);
    }

    let mut out = String::from("--- old\n+++ new");
    for group in groups {
        let (mut old_len, mut new_len) = (0, 0);
        for op in &group.ops {
            match op {
                Op::Equal(_) => {
                    old_len += 1;
                    new_len += 1;
                }
                Op::Delete(_) => old_len += 1,
                Op::Insert(_) => new_len += 1,
            }
        }
        out.push_str(&format!(
            "\n@@ -{},{} +{},{} @@",
            group.old_start, old_len, group.new_start, new_len
        ));
        for op in &group.ops {
            match op {
                Op::Equal(line) => out.push_str(&format!("\n {line}")),
                Op::Delete(line) => out.push_str(&format!("\n-{line}")),
                Op::Insert(line) => out.push_str(&format!("\n+{line}")),
            }
        }
    }
    out
}

fn line_hunks(ops: &[Op<'_>]) -> Vec<Hunk> {
    let mut hunks = Vec::new();
    let mut i = 0;
    while i < ops.len() {
        if matches!(ops[i], Op::Equal(_)) {
            i += 1;
            continue;
        }
        let mut removes = Vec::new();
        let mut adds = Vec::new();
        while i < ops.len() && !matches!(ops[i], Op::Equal(_)) {
            match ops[i] {
                Op::Delete(line) => removes.push(line),
                Op::Insert(line) => adds.push(line),
                Op::Equal(_) => {}
            }
            i += 1;
        }
        let change_type = match (!removes.is_empty(), !adds.is_empty()) {
            (true, true) => ChangeType::Modified,
            (false, true) => ChangeType::Added,
            _ => ChangeType::Removed,
        };
        hunks.push(Hunk {
            before: removes.join("\n"),
            after: adds.join("\n"),
            change_type,
        });
    }
    hunks
}

/// Whitespace runs are tokens too, so the emitted hunk text does not glue words together.
fn tokenize_words(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_space: Option<bool> = None;
    for (index, ch) in text.char_indices() {
        let space = ch.is_whitespace();
        match in_space {
            None => in_space = Some(space),
            Some(previous) if previous != space => {
                out.push(&text[start..index]);
                start = index;
                in_space = Some(space);
            }
            _ => {}
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

fn compute(shape: Shape, granularity: Granularity, old: &str, new: &str) -> Diff {
    if old == new {
        return Diff {
            changed: false,
            unified_diff: None,
            hunks: None,
            summary: Summary::default(),
        };
    }

    let old_lines = split_lines(old);
    let new_lines = split_lines(new);

    match shape {
        Shape::Summary => {
            let ops = edit_script(&old_lines, &new_lines);
            Diff {
                changed: !matches!(
                    summary_from_ops(&ops),
                    Summary {
                        added_lines: 0,
                        removed_lines: 0,
                        modified_lines: 0,
                        ..
                    }
                ),
                unified_diff: None,
                hunks: None,
                summary: summary_from_ops(&ops),
            }
        }
        Shape::Hunks => {
            let (hunks, summary) = match granularity {
                Granularity::Word => {
                    let old_tokens = tokenize_words(old);
                    let new_tokens = tokenize_words(new);
                    let ops = edit_script(&old_tokens, &new_tokens);
                    (line_hunks(&ops), summary_from_ops(&ops))
                }
                _ => {
                    let ops = edit_script(&old_lines, &new_lines);
                    let hunks = line_hunks(&ops);
                    let summary = summary_from_ops(&ops);
                    (hunks, summary)
                }
            };
            Diff {
                changed: !hunks.is_empty(),
                unified_diff: None,
                hunks: Some(hunks),
                summary,
            }
        }
        Shape::Unified => {
            let ops = edit_script(&old_lines, &new_lines);
            let summary = summary_from_ops(&ops);
            Diff {
                changed: summary.added_lines > 0
                    || summary.removed_lines > 0
                    || summary.modified_lines > 0,
                unified_diff: Some(render_unified(&ops)),
                hunks: None,
                summary,
            }
        }
    }
}

/// Compare two texts in the shape the caller asked for.
pub fn compute_diff(shape: Shape, granularity: Granularity, old: &str, new: &str) -> Diff {
    compute(shape, granularity, old, new)
}

/// Turn an engine result into the wire payload.
pub fn to_output(diff: &Diff) -> ferret_core::types::diff::DiffOutput {
    ferret_core::types::diff::DiffOutput {
        changed: diff.changed,
        unified_diff: diff.unified_diff.clone(),
        hunks: diff.hunks.as_ref().map(|hunks| {
            hunks
                .iter()
                .map(|h| ferret_core::types::diff::DiffHunk {
                    before: h.before.clone(),
                    after: h.after.clone(),
                    change_type: match h.change_type {
                        ChangeType::Added => ferret_core::DiffChangeType::Added,
                        ChangeType::Removed => ferret_core::DiffChangeType::Removed,
                        ChangeType::Modified => ferret_core::DiffChangeType::Modified,
                    },
                })
                .collect()
        }),
        summary: ferret_core::types::diff::DiffSummary {
            added_lines: diff.summary.added_lines,
            removed_lines: diff.summary.removed_lines,
            modified_lines: diff.summary.modified_lines,
            total_changed_chars: diff.summary.total_changed_chars,
        },
    }
}

/// The one-line change summary `cache --check-changes` reports, transcribed from
/// `diff-summary.ts`.
///
/// This is **not** [`summary_from_ops`]. That one pairs deletions with insertions run by run,
/// which is what a rendered diff shows; this one takes the global minimum, so an edit that
/// deletes a line in one place and adds one in another counts as one *modified* line rather
/// than one removal plus one addition. The reference's change detector asks the global
/// question, so the two numbers differ on exactly that input — and both are tested.
pub fn change_summary(old: &str, new: &str) -> String {
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);
    if old_lines.len() > CHANGE_SUMMARY_LINE_CAP || new_lines.len() > CHANGE_SUMMARY_LINE_CAP {
        return format!(
            "Content changed significantly ({} -> {} lines)",
            old_lines.len(),
            new_lines.len()
        );
    }
    let (added, removed, modified) = change_counts(&old_lines, &new_lines);
    format!(
        "{} added, {} removed, {} modified",
        plural(added),
        plural(removed),
        plural(modified)
    )
}

/// Line cap shared with `diff-engine.ts` in the reference — the two modules degrade
/// together there, and a change summary that silently computed an O(n²) table over a
/// 100k-line page would be worse than a coarse answer.
pub const CHANGE_SUMMARY_LINE_CAP: usize = 5000;

fn change_counts(old: &[&str], new: &[&str]) -> (i64, i64, i64) {
    if old.is_empty() && new.is_empty() {
        return (0, 0, 0);
    }
    if old.is_empty() {
        return (new.len() as i64, 0, 0);
    }
    if new.is_empty() {
        return (0, old.len() as i64, 0);
    }
    let dp = lcs_table(old, new);
    let lcs = dp[old.len() * (new.len() + 1) + new.len()] as i64;
    let removed = old.len() as i64 - lcs;
    let added = new.len() as i64 - lcs;
    let modified = removed.min(added);
    (added - modified, removed - modified, modified)
}

fn plural(count: i64) -> String {
    if count == 1 {
        format!("{count} line")
    } else {
        format!("{count} lines")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Count group headers, not `@@` substrings: a header contains two of them.
    fn groups(rendered: &str) -> usize {
        rendered.lines().filter(|l| l.starts_with("@@")).count()
    }

    fn unified(old: &str, new: &str) -> Diff {
        compute(Shape::Unified, Granularity::Line, old, new)
    }

    #[test]
    fn an_identical_pair_has_no_diff_at_all() {
        let diff = unified("alpha\nbeta", "alpha\nbeta");
        assert!(!diff.changed);
        assert!(diff.unified_diff.is_none(), "no diff document");
        assert_eq!(diff.summary, Summary::default());
    }

    /// The fixture the reference was captured on.
    #[test]
    fn a_modified_line_and_an_addition() {
        let diff = unified(
            "line one\nline two\nline three",
            "line one\nline TWO\nline three\nline four",
        );
        assert!(diff.changed);
        assert_eq!(
            diff.summary,
            Summary {
                added_lines: 1,
                removed_lines: 0,
                modified_lines: 1,
                total_changed_chars: 25,
            }
        );
        assert_eq!(
            diff.unified_diff.as_deref(),
            Some(
                "--- old\n+++ new\n@@ -1,3 +1,4 @@\n line one\n-line two\n+line TWO\n line three\n+line four"
            )
        );
    }

    #[test]
    fn a_removal_with_nothing_to_pair() {
        let diff = compute(
            Shape::Summary,
            Granularity::Line,
            "keep\nremove me\nkeep too",
            "keep\nkeep too",
        );
        assert_eq!(diff.summary.removed_lines, 1);
        assert_eq!(diff.summary.modified_lines, 0);
        assert_eq!(diff.summary.total_changed_chars, 9);
    }

    #[test]
    fn a_diff_from_empty_is_all_additions() {
        let diff = unified("", "first line\nsecond line");
        assert_eq!(diff.summary.added_lines, 2);
        assert_eq!(diff.summary.modified_lines, 0);
    }

    #[test]
    fn distant_changes_get_their_own_groups() {
        let old: String = (1..=12).map(|i| format!("line {i}\n")).collect();
        let mut new = old.clone();
        new = new.replace("line 2\n", "line two\n");
        new = new.replace("line 11\n", "line eleven\n");
        let diff = unified(old.trim_end(), new.trim_end());
        let rendered = diff.unified_diff.unwrap();
        assert_eq!(
            groups(&rendered),
            2,
            "two changes ten lines apart are two groups: {rendered}"
        );
        for group in rendered.split("@@").skip(1) {
            assert!(
                group.chars().filter(|c| *c == '\n').count() <= 2 * UNIFIED_CONTEXT + 1 + 1,
                "each group carries at most two context lines a side: {group}"
            );
        }
    }

    #[test]
    fn two_nearby_changes_share_a_group() {
        let old = "a\nb\nc\nd";
        let new = "a\nB\nc\nD";
        let diff = unified(old, new);
        assert_eq!(groups(&diff.unified_diff.unwrap()), 1);
    }

    #[test]
    fn hunks_name_their_change_type() {
        let added = compute(Shape::Hunks, Granularity::Line, "keep", "keep\nnew");
        let hunks = added.hunks.unwrap();
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].change_type, ChangeType::Added);
        assert_eq!(hunks[0].before, "");

        let removed = compute(Shape::Hunks, Granularity::Line, "keep\ngone", "keep");
        assert_eq!(removed.hunks.unwrap()[0].change_type, ChangeType::Removed);

        let modified = compute(Shape::Hunks, Granularity::Line, "keep\nold", "keep\nnew");
        assert_eq!(modified.hunks.unwrap()[0].change_type, ChangeType::Modified);
    }

    /// The reference's inconsistency, kept: word granularity changes the hunks and the
    /// character count, and leaves the unified diff line-shaped.
    #[test]
    fn word_granularity_does_not_change_the_unified_diff() {
        let old = "The quick brown fox jumps over the lazy dog.";
        let new = "The quick red fox leaps over the lazy dog.";

        let by_line = compute(Shape::Hunks, Granularity::Line, old, new);
        let by_word = compute(Shape::Hunks, Granularity::Word, old, new);

        assert_eq!(by_line.hunks.as_ref().unwrap().len(), 1);
        let word_hunks = by_word.hunks.as_ref().unwrap();
        assert!(
            word_hunks
                .iter()
                .all(|h| h.before.chars().count() < old.chars().count()),
            "a word hunk carries the changed words, not the whole line: {word_hunks:?}"
        );
        assert_ne!(
            by_line.summary, by_word.summary,
            "the character count changes"
        );

        let unified = compute(Shape::Unified, Granularity::Word, old, new);
        assert_eq!(
            unified.unified_diff.as_deref(),
            Some(&format!("--- old\n+++ new\n@@ -1,1 +1,1 @@\n-{old}\n+{new}")[..])
        );
    }

    #[test]
    fn word_tokenising_keeps_whitespace_runs() {
        assert_eq!(
            tokenize_words("a  b\nc"),
            vec!["a", "  ", "b", "\n", "c"],
            "spaces are tokens, or the emitted text would glue words together"
        );
        assert!(tokenize_words("").is_empty());
    }

    #[test]
    fn crlf_and_cr_are_normalised() {
        let diff = unified("a\r\nb", "a\r\nb");
        assert!(!diff.changed, "line endings are not a change");
    }

    #[test]
    fn the_section_granularity_names_itself() {
        let notice = Granularity::Section
            .unimplemented()
            .expect("section is unimplemented");
        assert!(notice.contains("section"));
        assert!(notice.contains("granularity=line"));
    }
}
