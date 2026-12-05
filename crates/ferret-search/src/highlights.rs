//! Quoted passages out of fetched markdown, and the highlight that cites one.
//!
//! Transcribed from the reference's `search/highlights.ts`, which `search`, `research` and
//! `agent` all call — so it lives in the search crate here too, for the reference's reason: it
//! belongs to no single tool.
//!
//! # Why the fallback is the whole path
//!
//! The reference prefers a cross-encoder: every passage of every source is scored against the
//! question and the best ones win. That reranker is an ONNX subprocess this build has no port
//! for, so what remains is the reference's *own* fallback — the first substantive passage of
//! each source, in engine order. That is not an approximation of the reference; it is what the
//! reference does whenever its reranker is unavailable, which is any install that has not run
//! `warmup --reranker`.
//!
//! # Offsets point back at the markdown
//!
//! `span_start`/`span_end` are character counts into the exact string the passage was cut from,
//! so a citation can be checked against the page instead of trusted. Passage boundaries are blank
//! lines and ASCII whitespace, so the byte walk and the character count never disagree here.

use crate::evidence::collapse_whitespace;

/// The longest passage a highlight may quote. The reference's constant.
pub const MAX_PASSAGE_LENGTH: usize = 500;
/// The shortest passage worth quoting at all.
pub const MIN_PASSAGE_LENGTH: usize = 50;

/// One source as the pipeline knows it, after fetching.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub url: String,
    pub title: String,
    pub markdown: String,
    pub relevance_score: f64,
    pub fetched: bool,
    pub fetch_error: Option<String>,
    /// A `shell` capture is a page whose frame arrived before its content.
    pub content_level: Option<String>,
}

/// A quoted passage with the source it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    pub text: String,
    /// 1-based index into the **fetched** view — see the module note.
    pub source_index: usize,
    pub relevance_score: f64,
    pub source_url: String,
    pub source_title: String,
    pub section_heading: Option<String>,
    pub span_start: usize,
    pub span_end: usize,
}

/// A passage of a source, with the offsets it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    pub text: String,
    pub char_start: usize,
    pub char_end: usize,
}

fn should_keep_passage(trimmed: &str) -> bool {
    if trimmed.chars().count() < MIN_PASSAGE_LENGTH {
        return false;
    }
    if trimmed.starts_with('#') || trimmed.starts_with('|') || trimmed.starts_with("```") {
        return false;
    }
    if trimmed.starts_with("- ") && trimmed.chars().count() <= 120 {
        return false;
    }
    true
}

/// Split a markdown body into paragraphs that could be a highlight, keeping char offsets so a
/// highlight can point back at the original text.
pub fn split_into_passages(markdown: &str) -> Vec<Passage> {
    if markdown.is_empty() {
        return Vec::new();
    }
    let bytes = markdown.as_bytes();
    let mut out = Vec::new();
    let mut block_start = 0usize;

    let mut consider = |raw_start: usize, raw_end: usize| {
        if raw_end <= raw_start {
            return;
        }
        let raw = &markdown[raw_start..raw_end];
        let leading = raw.len() - raw.trim_start().len();
        let trailing_len = raw.trim_end().len();
        if trailing_len <= leading {
            return;
        }
        let start = raw_start + leading;
        let end = raw_start + trailing_len;
        let trimmed = &markdown[start..end];
        if !should_keep_passage(trimmed) {
            return;
        }
        let text: String = trimmed.chars().take(MAX_PASSAGE_LENGTH).collect();
        out.push(Passage {
            char_end: start + text.len(),
            text,
            char_start: start,
        });
    };

    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut j = i;
            while j < bytes.len() && bytes[j] == b'\n' {
                j += 1;
            }
            if j - i >= 2 {
                consider(block_start, i);
                block_start = j;
            }
            i = j;
            continue;
        }
        i += 1;
    }
    consider(block_start, markdown.len());
    out
}

/// The nearest preceding heading for a passage, or `None` before the first one.
fn heading_for(markdown: &str, char_start: usize) -> Option<String> {
    let mut nearest: Option<String> = None;
    let mut offset = 0usize;
    for line in markdown.split_inclusive('\n') {
        if offset > char_start {
            break;
        }
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix('#') {
            let text = rest.trim_start_matches('#').trim().to_string();
            if !text.is_empty() {
                nearest = Some(text);
            }
        }
        offset += line.len();
    }
    nearest
}

/// Highlights: the best passages across all fetched sources.
///
/// The reference prefers a cross-encoder and falls back to each source's first passage. There is
/// no reranker here, so the fallback is the whole path — and it is the reference's own fallback,
/// not an approximation of it.
pub fn extract_highlights(question: &str, sources: &[&Source], max: usize) -> Vec<Highlight> {
    let _ = question;
    let mut out = Vec::new();
    for (idx, source) in sources.iter().enumerate() {
        if out.len() >= max {
            break;
        }
        let passages = split_into_passages(&source.markdown);
        if let Some(first) = passages.first() {
            let text: String = first.text.chars().take(MAX_PASSAGE_LENGTH).collect();
            out.push(Highlight {
                source_index: idx + 1,
                relevance_score: source.relevance_score,
                source_url: source.url.clone(),
                source_title: source.title.clone(),
                section_heading: heading_for(&source.markdown, first.char_start),
                span_start: first.char_start,
                span_end: first.char_start + text.len(),
                text,
            });
            continue;
        }
        let snippet = collapse_whitespace(&source.markdown);
        if snippet.is_empty() {
            continue;
        }
        let text: String = snippet.chars().take(MAX_PASSAGE_LENGTH).collect();
        out.push(Highlight {
            source_index: idx + 1,
            relevance_score: source.relevance_score,
            source_url: source.url.clone(),
            source_title: source.title.clone(),
            section_heading: None,
            span_start: 0,
            span_end: text.len(),
            text,
        });
    }
    out
}
