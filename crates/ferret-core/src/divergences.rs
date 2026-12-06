//! The divergence register.
//!
//! Mirrors `openspec/specs/core/parity/divergences.md`. The parity
//! check reports a mismatch covered here as `known divergence: <id>` instead of
//! failing, so the register must live in code where the check can read it.
//!
//! A test asserts the ids match the markdown, so neither can drift.

/// One behaviour the port intentionally does not reproduce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Divergence {
    /// Matches the heading id in `divergences.md`, e.g. `D-1`.
    pub id: &'static str,
    /// Why the port differs. Printed by the parity check next to the exemption.
    pub reason: &'static str,
}

pub const DIVERGENCES: &[Divergence] = &[
    Divergence {
        id: "D-1",
        reason: "the reference never caches page bodies on `search` — its content-fetch stage \
                 outlives `closeDatabase()` in the one-shot CLI path. That is a shutdown race, \
                 not a design, and reproducing it would make a repeated search pay twice.",
    },
    Divergence {
        id: "D-2",
        reason: "a missing browser tier fails fast with `browser_unavailable` instead of \
                 installing a 175 MB engine inside the request. The reference's auto-install \
                 also hides a pinned-revision mismatch and hangs the call past 120s.",
    },
    Divergence {
        id: "D-4",
        reason: "an answer set with no results is not written to `search_cache`. An empty set is                  indistinguishable from 'every engine was blocked right now' — 41% of the baseline                  capture — and storing it would serve a transient block from storage for a whole                  TTL without asking an engine.",
    },
    Divergence {
        id: "D-5",
        reason: "`cache --check-changes` re-fetches on the CLI surface, which the reference's \
                 CLI cannot: it calls its own handler without a router and reports \
                 'no router available for re-fetch' for every entry. The MCP path is the \
                 contract and does work; reproducing a wiring omission would make this port's \
                 CLI strictly worse for no compatibility gain.",
    },
    Divergence {
        id: "D-6",
        reason: "the cache database is `<data dir>/cache.db`, not the reference's `wigolo.db`: \
                 naming a file after a different program inside this one's own data directory \
                 would be the confusing choice. The schema is interchangeable and every \
                 cross-implementation check copies the file; the path is not shared",
    },
    Divergence {
        id: "D-7",
        reason: "extracted prose is not comparable across implementations — a different readability \
                 and markdown stack produces different text from the same page — and `links`/`images` \
                 are capped at 200/100 where the reference caps neither. Shape and order are \
                 compared; the arrays' contents are not",
    },
    Divergence {
        id: "D-3",
        reason: "the `warning` -> `notice` rename exists once, in a typed projection, instead \
                 of separately in the CLI formatter and the MCP content builder. Same observable \
                 output; one place to disagree with itself removed.",
    },
];

pub fn find(id: &str) -> Option<&'static Divergence> {
    DIVERGENCES.iter().find(|d| d.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The register and the markdown are two representations of one fact. If they
    /// diverge, the parity check exempts something nobody documented.
    ///
    /// The markdown lives in the standing spec rather than in the change that first
    /// introduced it: divergences outlive their originating change, and a path
    /// through `changes/archive/` would be a dated path this file cannot survive.
    #[test]
    fn register_matches_the_markdown() {
        let md = include_str!("../../../openspec/specs/core/parity/divergences.md");
        let documented: Vec<&str> = md
            .lines()
            .filter_map(|l| {
                let rest = l.strip_prefix("## D-")?;
                let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if num.is_empty() {
                    None
                } else {
                    Some(Box::leak(format!("D-{num}").into_boxed_str()) as &str)
                }
            })
            .collect();

        assert!(
            !documented.is_empty(),
            "no divergence headings parsed from the markdown"
        );
        for id in documented {
            assert!(
                find(id).is_some(),
                "{id} is documented but missing from DIVERGENCES"
            );
        }
        for d in DIVERGENCES {
            assert!(
                include_str!("../../../openspec/specs/core/parity/divergences.md")
                    .contains(&format!("## {}", d.id)),
                "{} is in DIVERGENCES but not documented",
                d.id
            );
        }
    }
}
