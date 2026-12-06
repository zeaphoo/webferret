//! Two texts, and an honest answer about what changed between them.
//!
//! Behaviour is specified in `docs/spec/diff.md` and pinned by the six captures under
//! `testdata/snapshots/diff/`. This module is *an* implementation of that specification, not the only
//! possible one: nothing here depends on how the specification came to be written.
//!
//! # Shape of the implementation
//!
//! The work is two layers, and keeping them apart is what makes the renderers small:
//!
//! 1. [`segments`] — an LCS over lines (or word tokens, for `granularity: word`) collapsed into a
//!    [`Segment`] list: runs of unchanged lines, and *edits* that carry their removed and added
//!    lines together. Collapsing at this layer means nobody downstream has to put a removal back
//!    before its insertion; the edit already holds them in that order.
//! 2. the renderers — unified, hunks, summary — each walking that list once.
//!
//! The [`Summary`] is computed **once**, from the segments, and reused by all three shapes. The
//! previous implementation recomputed it per shape and had three copies of the pairing rule.
//!
//! # Three rules that look arbitrary and are not
//!
//! * `granularity` selects how **hunks** are grouped. The unified diff is line-shaped regardless,
//!   because that is the format `patch` reads; token fragments in a unified body produce a diff
//!   nothing can apply.
//! * `total_changed_chars` counts **both sides**: a replaced line costs its old length plus its new
//!   length. That is what makes the number comparable between a line diff and a word diff.
//! * An identical pair answers `{changed: false, summary: zeros}` and carries **no diff key at
//!   all**. An empty string would be a different value for the same meaning.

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

    /// The notice for a granularity this build does not implement.
    ///
    /// Refused by name rather than silently treated as `line`: a caller who asked for sections and
    /// received a line diff has been told something false about its own request.
    pub fn unimplemented(self) -> Option<&'static str> {
        match self {
            Self::Line | Self::Word => None,
            Self::Section => Some(
                "granularity=section is not implemented in this build; it needs the markdown \
                 section splitter. Use granularity=line or granularity=word.",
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

// ---------------------------------------------------------------- the script

/// One piece of the edit script.
///
/// Edits hold their removed lines and added lines **together**, in render order. That ordering is
/// the whole reason this type exists: an LCS backtrack can emit a removal and an insertion in
/// either order depending on how it breaks ties, and a diff that shows `+new` above `-old` is a
/// diff no patch tool reads as a replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment<'a> {
    Common(Vec<&'a str>),
    Edit {
        removed: Vec<&'a str>,
        added: Vec<&'a str>,
    },
}

/// Normalise line endings so a file that only changed `\r\n` to `\n` is not a change.
fn normalize_line_endings(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_string()
    }
}

/// Split into lines, dropping the empty tail a trailing newline would otherwise produce.
///
/// `split` keeps each line's text **without** its terminator: the character accounting in
/// [`Summary`] counts the line's own characters, and a newline is not part of any line.
fn split_lines(normalized: &str) -> Vec<&str> {
    if normalized.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<&str> = normalized.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

/// The LCS length table, packed row-major with width `new.len() + 1`.
fn lcs_lengths(old: &[&str], new: &[&str]) -> Vec<u32> {
    let width = new.len() + 1;
    let mut table = vec![0u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            table[i * width + j] = if old[i] == new[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    table
}

/// Collapse a line (or token) sequence difference into [`Segment`]s.
///
/// The backtrack walks forward from `(0, 0)` using the suffix table, which lets each contiguous
/// stretch of removals and insertions be collected into one `Edit` as it goes — no second pass to
/// reorder, because the removals and additions are appended to separate lists and only joined at
/// the end.
fn segments<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Segment<'a>> {
    let width = new.len() + 1;
    let table = lcs_lengths(old, new);

    let mut out: Vec<Segment<'a>> = Vec::new();
    let mut common: Vec<&'a str> = Vec::new();
    let mut removed: Vec<&'a str> = Vec::new();
    let mut added: Vec<&'a str> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);

    macro_rules! close_edit {
        () => {
            if !removed.is_empty() || !added.is_empty() {
                out.push(Segment::Edit {
                    removed: std::mem::take(&mut removed),
                    added: std::mem::take(&mut added),
                });
            }
        };
    }
    macro_rules! close_common {
        () => {
            if !common.is_empty() {
                out.push(Segment::Common(std::mem::take(&mut common)));
            }
        };
    }

    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            // A match ends any edit in flight, then joins the run of unchanged lines.
            close_edit!();
            common.push(old[i]);
            i += 1;
            j += 1;
        } else {
            // A mismatch ends any run of unchanged lines, then joins the edit in flight.
            close_common!();
            if table[(i + 1) * width + j] >= table[i * width + j + 1] {
                removed.push(old[i]);
                i += 1;
            } else {
                added.push(new[j]);
                j += 1;
            }
        }
    }
    // A drain at the end belongs to the edit already in flight, not to a new one: two adjacent
    // edits would render as two hunks with no context between them, which is not what happened.
    if i < old.len() {
        close_common!();
        removed.extend_from_slice(&old[i..]);
    }
    if j < new.len() {
        close_common!();
        added.extend_from_slice(&new[j..]);
    }
    close_edit!();
    close_common!();
    out
}

// ---------------------------------------------------------------- the summary

/// Count lines and characters over the script.
///
/// Pairing is decided here, once: within one edit, `min(removed, added)` lines are *modified* and
/// the rest are additions or removals. Every renderer that needs counts reads this.
fn summarise(script: &[Segment<'_>]) -> Summary {
    let mut summary = Summary::default();
    for segment in script {
        let Segment::Edit { removed, added } = segment else {
            continue;
        };
        let pairs = removed.len().min(added.len());
        summary.modified_lines += pairs as i64;
        summary.removed_lines += (removed.len() - pairs) as i64;
        summary.added_lines += (added.len() - pairs) as i64;
        // Both sides, always: a replaced line costs its old length plus its new length.
        summary.total_changed_chars += removed
            .iter()
            .chain(added.iter())
            .map(|line| line.chars().count() as i64)
            .sum::<i64>();
    }
    summary
}

fn is_empty_summary(summary: &Summary) -> bool {
    summary.added_lines == 0 && summary.removed_lines == 0 && summary.modified_lines == 0
}

// ---------------------------------------------------------------- unified

/// One hunk's worth of the unified body: the lines to print and where the hunk starts.
struct Group<'a> {
    lines: Vec<UnifiedLine<'a>>,
    old_start: usize,
    new_start: usize,
}

#[derive(Clone, Copy)]
enum UnifiedLine<'a> {
    Context(&'a str),
    Removed(&'a str),
    Added(&'a str),
}

/// Render a unified diff with two lines of context on each side.
///
/// Two changes separated by more than twice the context become separate groups; fewer than that and
/// the trailing context of the first and the leading context of the second would be the same lines,
/// so one group is what a reader expects.
fn render_unified(script: &[Segment<'_>]) -> String {
    let mut groups: Vec<Group<'_>> = Vec::new();
    // How many unchanged lines we have seen since the last edit, and the ones we would print if
    // another edit turned up.
    let mut trailing_context: Vec<UnifiedLine<'_>> = Vec::new();
    let mut current: Option<Group<'_>> = None;
    let (mut old_line, mut new_line) = (1usize, 1usize);

    for segment in script {
        match segment {
            Segment::Common(lines) => {
                for line in lines {
                    let position = UnifiedLine::Context(line);
                    match current.as_mut() {
                        Some(group) => {
                            group.lines.push(position);
                            trailing_context.push(position);
                            if trailing_context.len() > 2 * UNIFIED_CONTEXT {
                                // Too much context to keep: close this group and carry the last
                                // `UNIFIED_CONTEXT` lines forward as the next one's lead-in.
                                let keep =
                                    group.lines.len() - (trailing_context.len() - UNIFIED_CONTEXT);
                                group.lines.truncate(keep);
                                groups.push(current.take().expect("a group is open"));
                                trailing_context = trailing_context
                                    [trailing_context.len() - UNIFIED_CONTEXT..]
                                    .to_vec();
                                old_line += 1;
                                new_line += 1;
                                // `trailing_context` now holds the lines already counted.
                                continue;
                            }
                        }
                        None => {
                            trailing_context.push(position);
                            if trailing_context.len() > UNIFIED_CONTEXT {
                                trailing_context.remove(0);
                            }
                        }
                    }
                    old_line += 1;
                    new_line += 1;
                }
            }
            Segment::Edit { removed, added } => {
                let group = current.get_or_insert_with(|| {
                    let old_start = old_line - trailing_context.len();
                    let new_start = new_line - trailing_context.len();
                    Group {
                        lines: std::mem::take(&mut trailing_context),
                        old_start,
                        new_start,
                    }
                });
                for line in removed {
                    group.lines.push(UnifiedLine::Removed(line));
                    old_line += 1;
                }
                for line in added {
                    group.lines.push(UnifiedLine::Added(line));
                    new_line += 1;
                }
                trailing_context.clear();
            }
        }
    }

    if let Some(mut group) = current {
        // The final group keeps at most `UNIFIED_CONTEXT` lines of trailing context.
        let trailing = group
            .lines
            .iter()
            .rev()
            .take_while(|line| matches!(line, UnifiedLine::Context(_)))
            .count();
        if trailing > UNIFIED_CONTEXT {
            let keep = group.lines.len() - (trailing - UNIFIED_CONTEXT);
            group.lines.truncate(keep);
        }
        groups.push(group);
    }

    let mut out = String::from("--- old\n+++ new");
    for group in groups {
        let (mut old_len, mut new_len) = (0usize, 0usize);
        for line in &group.lines {
            match line {
                UnifiedLine::Context(_) => {
                    old_len += 1;
                    new_len += 1;
                }
                UnifiedLine::Removed(_) => old_len += 1,
                UnifiedLine::Added(_) => new_len += 1,
            }
        }
        out.push_str(&format!(
            "\n@@ -{},{} +{},{} @@",
            group.old_start, old_len, group.new_start, new_len
        ));
        for line in &group.lines {
            let (prefix, text) = match line {
                UnifiedLine::Context(text) => (' ', text),
                UnifiedLine::Removed(text) => ('-', text),
                UnifiedLine::Added(text) => ('+', text),
            };
            out.push('\n');
            out.push(prefix);
            out.push_str(text);
        }
    }
    out
}

// ---------------------------------------------------------------- hunks

/// One hunk per edit.
///
/// `before` and `after` are the removed and added texts **joined with newlines**, which is why an
/// insertion that included a blank line renders with a leading `\n` — the blank line and the
/// sentence are two lines, joined.
fn hunks_from(script: &[Segment<'_>]) -> Vec<Hunk> {
    script
        .iter()
        .filter_map(|segment| match segment {
            Segment::Common(_) => None,
            Segment::Edit { removed, added } => Some(Hunk {
                before: removed.join("\n"),
                after: added.join("\n"),
                change_type: match (removed.is_empty(), added.is_empty()) {
                    (true, _) => ChangeType::Added,
                    (_, true) => ChangeType::Removed,
                    _ => ChangeType::Modified,
                },
            }),
        })
        .collect()
}

/// Whitespace runs are tokens too, so joining tokens back together does not glue words.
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

// ---------------------------------------------------------------- entry points

/// Compare two texts in the shape the caller asked for.
pub fn compute_diff(shape: Shape, granularity: Granularity, old: &str, new: &str) -> Diff {
    let old_normalized = normalize_line_endings(old);
    let new_normalized = normalize_line_endings(new);

    // Normalising first, then comparing: a file whose only change is CRLF to LF has not changed,
    // and a `changed: true` carrying an empty diff would be the worst of both answers.
    if old_normalized == new_normalized {
        return Diff {
            changed: false,
            unified_diff: None,
            hunks: None,
            summary: Summary::default(),
        };
    }

    let old_lines = split_lines(&old_normalized);
    let new_lines = split_lines(&new_normalized);

    let (script, summary) = match (shape, granularity) {
        // Word granularity is only reachable through hunks; the unified body stays line-shaped.
        (Shape::Hunks, Granularity::Word) => {
            let old_tokens = tokenize_words(&old_normalized);
            let new_tokens = tokenize_words(&new_normalized);
            let script = segments(&old_tokens, &new_tokens);
            let summary = summarise(&script);
            (script, summary)
        }
        _ => {
            let script = segments(&old_lines, &new_lines);
            let summary = summarise(&script);
            (script, summary)
        }
    };

    match shape {
        Shape::Summary => Diff {
            changed: !is_empty_summary(&summary),
            unified_diff: None,
            hunks: None,
            summary,
        },
        Shape::Hunks => {
            let hunks = hunks_from(&script);
            Diff {
                changed: !hunks.is_empty(),
                unified_diff: None,
                hunks: Some(hunks),
                summary,
            }
        }
        Shape::Unified => Diff {
            changed: !is_empty_summary(&summary),
            unified_diff: Some(render_unified(&script)),
            hunks: None,
            summary,
        },
    }
}

/// Project onto the wire type the contract generates.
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

/// Above this many lines on either side, the change summary stops counting and says so.
pub const CHANGE_SUMMARY_LINE_CAP: usize = 5000;

/// The one-line change summary a change check reports.
///
/// This is **not** [`Summary`], and the difference is deliberate. `Summary` pairs deletions with
/// insertions **within each run**, which is what a rendered diff shows. This function takes the
/// **global** minimum instead, so an edit that deletes a line in one place and adds one in another
/// counts as one *modified* line rather than one removal plus one addition.
///
/// A change *detector* wants the global question — "did this page get edited, or did it get
/// rewritten?" — while a diff *renderer* must answer per run. Two functions, both pinned by tests,
/// because they disagree on exactly the input that matters.
pub fn change_summary(old: &str, new: &str) -> String {
    let old_normalized = normalize_line_endings(old);
    let new_normalized = normalize_line_endings(new);
    let old_lines = split_lines(&old_normalized);
    let new_lines = split_lines(&new_normalized);

    if old_lines.len() > CHANGE_SUMMARY_LINE_CAP || new_lines.len() > CHANGE_SUMMARY_LINE_CAP {
        return format!(
            "Content changed significantly ({} -> {} lines)",
            old_lines.len(),
            new_lines.len()
        );
    }

    let (added, removed, modified) = global_change_counts(&old_lines, &new_lines);
    format!(
        "{} added, {} removed, {} modified",
        plural(added),
        plural(removed),
        plural(modified)
    )
}

/// Added, removed and modified counts using the **global** minimum as the modified count.
fn global_change_counts(old: &[&str], new: &[&str]) -> (i64, i64, i64) {
    if old.is_empty() && new.is_empty() {
        return (0, 0, 0);
    }
    if old.is_empty() {
        return (new.len() as i64, 0, 0);
    }
    if new.is_empty() {
        return (0, old.len() as i64, 0);
    }
    // The table is suffix-shaped, so the whole-sequence length is its first cell.
    let common = lcs_lengths(old, new)[0] as i64;
    let removed = old.len() as i64 - common;
    let added = new.len() as i64 - common;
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

    fn unified(old: &str, new: &str) -> Diff {
        compute_diff(Shape::Unified, Granularity::Line, old, new)
    }

    fn groups(rendered: &str) -> usize {
        rendered.matches("\n@@ ").count()
    }

    #[test]
    fn an_identical_pair_has_no_diff_key_at_all() {
        let diff = unified("alpha\nbeta", "alpha\nbeta");
        assert!(!diff.changed);
        assert_eq!(diff.unified_diff, None, "absent, not empty");
        assert_eq!(diff.summary, Summary::default());
    }

    #[test]
    fn a_modified_line_and_an_addition() {
        let diff = unified(
            "line one\nline two\nline three",
            "line one\nline TWO\nline three\nline four",
        );
        assert!(diff.changed);
        assert_eq!(
            diff.unified_diff.as_deref(),
            Some(
                "--- old\n+++ new\n@@ -1,3 +1,4 @@\n line one\n-line two\n+line TWO\n line three\n+line four"
            )
        );
        assert_eq!(
            diff.summary,
            Summary {
                added_lines: 1,
                removed_lines: 0,
                modified_lines: 1,
                total_changed_chars: 8 + 8 + 9,
            }
        );
    }

    #[test]
    fn a_removal_with_nothing_to_pair() {
        let diff = compute_diff(
            Shape::Summary,
            Granularity::Line,
            "keep\nremove me\nkeep too",
            "keep\nkeep too",
        );
        assert!(diff.changed);
        assert_eq!(diff.summary.removed_lines, 1);
        assert_eq!(diff.summary.added_lines, 0);
        assert_eq!(diff.summary.modified_lines, 0);
        assert_eq!(diff.summary.total_changed_chars, 9);
        assert_eq!(diff.unified_diff, None, "the summary shape carries no text");
    }

    #[test]
    fn a_diff_from_empty_is_all_additions() {
        let diff = unified("", "first line\nsecond line");
        assert_eq!(
            diff.unified_diff.as_deref(),
            Some("--- old\n+++ new\n@@ -1,0 +1,2 @@\n+first line\n+second line"),
            "an empty side starts at line 1 with a count of 0"
        );
        assert_eq!(diff.summary.added_lines, 2);
        assert_eq!(diff.summary.total_changed_chars, 10 + 11);
    }

    #[test]
    fn distant_changes_get_their_own_groups() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj";
        let new = "A\nb\nc\nd\ne\nf\ng\nh\ni\nJ";
        let rendered = unified(old, new).unified_diff.expect("a diff");
        assert_eq!(
            groups(&rendered),
            2,
            "eight unchanged lines split the groups"
        );
    }

    #[test]
    fn two_nearby_changes_share_a_group() {
        // Four unchanged lines between two edits is exactly the merge threshold.
        let old = "a\nb\nc\nd\ne\nf";
        let new = "A\nb\nc\nd\ne\nF";
        let rendered = unified(old, new).unified_diff.expect("a diff");
        assert_eq!(groups(&rendered), 1);
    }

    #[test]
    fn context_is_two_lines_on_each_side() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8";
        let new = "1\n2\n3\nX\n5\n6\n7\n8";
        let rendered = unified(old, new).unified_diff.expect("a diff");
        assert_eq!(
            rendered,
            "--- old\n+++ new\n@@ -2,5 +2,5 @@\n 2\n 3\n-4\n+X\n 5\n 6"
        );
    }

    #[test]
    fn the_final_group_drops_surplus_trailing_context() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8";
        let new = "1\n2\n3\nX\n5\n6\n7\n8";
        let rendered = unified(old, new).unified_diff.expect("a diff");
        assert!(rendered.ends_with(" 6"), "{rendered}");
        assert!(!rendered.contains(" 7"), "{rendered}");
    }

    #[test]
    fn hunks_name_their_change_type() {
        let diff = compute_diff(
            Shape::Hunks,
            Granularity::Line,
            "# Title\n\nIntro paragraph.\n\n## Section\n\nBody text here.",
            "# Title\n\nIntro paragraph changed.\n\n## Section\n\nBody text here.\n\nA new closing paragraph.",
        );
        let hunks = diff.hunks.expect("hunks");
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].change_type, ChangeType::Modified);
        assert_eq!(hunks[0].before, "Intro paragraph.");
        assert_eq!(hunks[0].after, "Intro paragraph changed.");
        assert_eq!(hunks[1].change_type, ChangeType::Added);
        assert_eq!(hunks[1].before, "");
        // Two added lines joined with a newline: the blank line is why the text begins with one.
        assert_eq!(hunks[1].after, "\nA new closing paragraph.");
        assert_eq!(diff.summary.added_lines, 2);
        assert_eq!(diff.summary.modified_lines, 1);
        assert_eq!(
            diff.summary.total_changed_chars,
            16 + 24 + 24,
            "the blank added line costs nothing"
        );
    }

    #[test]
    fn word_granularity_does_not_change_the_unified_diff() {
        let line = unified("The quick brown fox jumps.", "The quick red fox leaps.");
        let word = compute_diff(
            Shape::Unified,
            Granularity::Word,
            "The quick brown fox jumps.",
            "The quick red fox leaps.",
        );
        assert_eq!(line.unified_diff, word.unified_diff);
    }

    #[test]
    fn word_granularity_narrows_the_hunks() {
        let line = compute_diff(
            Shape::Hunks,
            Granularity::Line,
            "The quick brown fox",
            "The quick red fox",
        );
        let word = compute_diff(
            Shape::Hunks,
            Granularity::Word,
            "The quick brown fox",
            "The quick red fox",
        );
        let line_hunk = &line.hunks.expect("hunks")[0];
        let word_hunk = &word.hunks.expect("hunks")[0];
        assert_eq!(line_hunk.before, "The quick brown fox");
        // Token granularity: only the words that changed, plus the space between them.
        assert!(word_hunk.before.len() < line_hunk.before.len());
        assert!(word_hunk.before.contains("brown"), "{word_hunk:?}");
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
        // And a CR-only file compares by content, not by terminator.
        let diff = unified("a\rb", "a\nb");
        assert!(!diff.changed);
    }

    #[test]
    fn a_trailing_newline_is_not_a_line() {
        let diff = unified("a\nb\n", "a\nb");
        assert!(!diff.changed, "a trailing newline does not add a line");
    }

    #[test]
    fn the_section_granularity_names_itself() {
        let notice = Granularity::Section.unimplemented().expect("a notice");
        assert!(notice.contains("not implemented"));
        assert!(Granularity::Line.unimplemented().is_none());
        assert!(Granularity::Word.unimplemented().is_none());
    }

    #[test]
    fn the_change_summary_counts_globally_not_per_run() {
        // A line removed in one place and one added in another: per-run pairing would say
        // "0 added, 1 removed, 0 modified"… and the global rule says one modified line.
        assert_eq!(
            change_summary("keep\nremove me\nkeep too", "keep\nkeep too\nadd me"),
            "0 lines added, 0 lines removed, 1 line modified"
        );
        // And the per-run renderer disagrees, which is the reason both exist.
        let diff = unified("keep\nremove me\nkeep too", "keep\nkeep too\nadd me");
        assert_eq!(diff.summary.removed_lines, 1);
        assert_eq!(diff.summary.added_lines, 1);
        assert_eq!(diff.summary.modified_lines, 0);
    }

    #[test]
    fn the_change_summary_reads_like_a_sentence() {
        assert_eq!(
            change_summary("a\nb", "a\nB"),
            "0 lines added, 0 lines removed, 1 line modified"
        );
        assert_eq!(
            change_summary("a", "a\nb"),
            "1 line added, 0 lines removed, 0 lines modified"
        );
        assert_eq!(
            change_summary("a\nb", "a"),
            "0 lines added, 1 line removed, 0 lines modified"
        );
        assert_eq!(
            change_summary("a", "a"),
            "0 lines added, 0 lines removed, 0 lines modified"
        );
    }

    #[test]
    fn an_enormous_text_reports_its_sizes_instead_of_counting() {
        let old = "x\n".repeat(CHANGE_SUMMARY_LINE_CAP + 1);
        let new = "y\n".repeat(CHANGE_SUMMARY_LINE_CAP + 1);
        let summary = change_summary(&old, &new);
        assert!(
            summary.starts_with("Content changed significantly"),
            "{summary}"
        );
        assert!(summary.contains("5001 -> 5001"), "{summary}");
    }

    #[test]
    fn the_script_holds_removals_before_additions_in_one_edit() {
        let old_lines = vec!["a", "b"];
        let new_lines = vec!["a", "c"];
        let script = segments(&old_lines, &new_lines);
        assert_eq!(
            script,
            vec![
                Segment::Common(vec!["a"]),
                Segment::Edit {
                    removed: vec!["b"],
                    added: vec!["c"]
                }
            ]
        );
    }

    #[test]
    fn a_trailing_drain_is_part_of_the_last_edit() {
        // Removing the tail must not produce a second edit segment, which would render as two
        // hunks with no context between them.
        let old_lines = vec!["a", "b", "c"];
        let new_lines = vec!["a"];
        let script = segments(&old_lines, &new_lines);
        assert_eq!(script.len(), 2, "{script:?}");
        assert_eq!(
            script[1],
            Segment::Edit {
                removed: vec!["b", "c"],
                added: vec![]
            }
        );
    }
}
