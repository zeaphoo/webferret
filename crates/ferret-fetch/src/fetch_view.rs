//! The view a `fetch` call asks for on top of the page itself: one section, and a character bound.
//!
//! Both are presentation of bytes that were already read, so they live after the ladder and before
//! the token budget. `docs/spec/fetch-view.md` is the written form.
//!
//! # Why a missing section empties the body
//!
//! Returning the whole page when the caller named a section is the silent-failure shape this
//! project keeps refusing: the caller parses a section-looking answer that is not the section.
//! Instead the body is empty and `metadata.section_matched` is `false`, so the miss is visible.

use ferret_core::fetch::FetchOutput;
use ferret_core::text::{extract_section, smart_truncate};

/// What the caller asked the page to be narrowed to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ViewOptions {
    pub section: Option<String>,
    pub section_index: usize,
    pub max_content_chars: Option<usize>,
}

impl ViewOptions {
    pub fn is_empty(&self) -> bool {
        self.section.is_none() && self.max_content_chars.is_none()
    }
}

/// Apply the view in place.
pub fn apply(payload: &mut FetchOutput, options: &ViewOptions) {
    if let Some(section) = options.section.as_deref() {
        match extract_section(&payload.markdown, section, options.section_index) {
            Some(content) => {
                payload.markdown = content;
                payload.metadata.section_matched = Some(true);
            }
            None => {
                payload.markdown.clear();
                payload.metadata.section_matched = Some(false);
            }
        }
    }
    if let Some(max) = options.max_content_chars {
        payload.markdown = smart_truncate(&payload.markdown, max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(markdown: &str) -> FetchOutput {
        FetchOutput {
            markdown: markdown.to_string(),
            ..FetchOutput::default()
        }
    }

    #[test]
    fn a_found_section_replaces_the_body_and_is_marked() {
        let mut page = payload("# Guide\n\nintro\n\n## Install\n\nsteps\n\n## Usage\n\nuse");
        apply(
            &mut page,
            &ViewOptions {
                section: Some("install".into()),
                ..Default::default()
            },
        );
        assert_eq!(page.markdown, "## Install\n\nsteps\n");
        assert_eq!(page.metadata.section_matched, Some(true));
    }

    #[test]
    fn a_missing_section_empties_the_body_instead_of_serving_the_page() {
        let mut page = payload("# Guide\n\ntext");
        apply(
            &mut page,
            &ViewOptions {
                section: Some("Deploy".into()),
                ..Default::default()
            },
        );
        assert!(page.markdown.is_empty());
        assert_eq!(page.metadata.section_matched, Some(false));
    }

    #[test]
    fn a_character_bound_cuts_at_a_boundary() {
        let mut page = payload(&format!("{}\n\n{}", "a".repeat(60), "b".repeat(80)));
        apply(
            &mut page,
            &ViewOptions {
                max_content_chars: Some(70),
                ..Default::default()
            },
        );
        assert!(page.markdown.starts_with(&"a".repeat(60)));
        assert!(page.markdown.ends_with("[... content truncated]"));
        assert!(page.metadata.section_matched.is_none());
    }

    #[test]
    fn no_view_leaves_the_payload_alone() {
        let mut page = payload("body");
        apply(&mut page, &ViewOptions::default());
        assert_eq!(page.markdown, "body");
        assert_eq!(page.metadata.section_matched, None);
    }
}
