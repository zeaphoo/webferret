//! The six engine pools.
//!
//! A vertical is a list of engines with a weight, a quality tier and two flags. The
//! reference's pools are reproduced entry for entry, because the *composition* is what a
//! caller observes: which engine names appear in `engine_telemetry` for a given query.
//!
//! Two flags need explaining, because dropping either would look harmless:
//!
//! - **`opt_in`** engines never run unless the caller names them. The reference marks its
//!   three long-tail web indexes this way after measuring them: `mojeek` answers most
//!   keyless callers with a challenge page, `marginalia` rate-limits a shared key
//!   aggressively, and `mwmbl` was on topic for 16 of 20 probes. They are available and
//!   off.
//! - **`secondary`** engines contribute results to fusion but cannot outvote the
//!   vertical's own engines. Without it, a general engine's brand-collision answer
//!   ("next" → next.co.uk) can dominate a code vertical that returned the right pages.

use ferret_core::Vertical;

use crate::engine::Quality;

/// One engine's place in a pool.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoolEntry {
    pub name: &'static str,
    pub weight: f64,
    pub quality: Quality,
    pub opt_in: bool,
    pub secondary: bool,
}

const fn entry(name: &'static str, weight: f64, quality: Quality) -> PoolEntry {
    PoolEntry {
        name,
        weight,
        quality,
        opt_in: false,
        secondary: false,
    }
}

const fn secondary(name: &'static str, weight: f64, quality: Quality) -> PoolEntry {
    PoolEntry {
        name,
        weight,
        quality,
        opt_in: false,
        secondary: true,
    }
}

/// An engine that runs only when the caller names it.
const fn opt_in(name: &'static str, weight: f64, quality: Quality) -> PoolEntry {
    PoolEntry {
        name,
        weight,
        quality,
        opt_in: true,
        secondary: true,
    }
}

/// Named in the reference's pools but **not built here**, with the reason.
///
/// Kept as data rather than as a comment so a reader can see the whole gap in one place,
/// and so a test can assert none of them is silently listed in a pool that would then
/// dispatch nothing. Each one is `optIn` in the reference (or key-gated), so a default
/// query is unaffected by their absence.
pub const DECLARED_NOT_BUILT: &[(&str, &str)] = &[(
    "rss",
    "only exists when the caller configured feeds, a surface this port does not have",
)];

/// The general web: what the reference dispatches by default.
///
/// Wikipedia is the only disagreement-prone entry: it answers "what is X" and stays
/// silent on "how do I fix X", which is why its weight is 0.6 rather than 1.0.
pub const GENERAL: &[PoolEntry] = &[
    entry("bing", 1.0, Quality::Medium),
    entry("duckduckgo", 1.0, Quality::Medium),
    entry("wikipedia", 0.6, Quality::High),
    opt_in("mojeek", 0.8, Quality::Low),
    opt_in("marginalia", 0.6, Quality::Low),
    opt_in("mwmbl", 0.6, Quality::Low),
];

/// Recent, dated, discussed. Three of its own engines, then the general fallback.
///
/// `bing_news` carries an underscore because that is the name the reference's adapter
/// reports, and the name is what every comparison sees.
pub const NEWS: &[PoolEntry] = &[
    entry("hn-algolia", 1.2, Quality::Medium),
    entry("lobsters", 1.0, Quality::Low),
    entry("bing_news", 0.9, Quality::Medium),
    secondary("duckduckgo", 0.9, Quality::Medium),
    opt_in("mojeek", 0.7, Quality::Low),
];

/// Somebody else's bug. Issue trackers and question sites first.
///
/// `github-code` is absent by default for the same reason it is in the reference:
/// GitHub's code-search API rejects unauthenticated requests, so a pool that included it
/// would spend a request per query to learn that. It joins only with a token, which this
/// build does not yet read; `m3a` owns that, and until then the pool is the reference's
/// token-free pool, which is what a default install has too.
pub const CODE: &[PoolEntry] = &[
    entry("stackoverflow", 1.0, Quality::High),
    entry("devdocs", 0.6, Quality::Low),
    secondary("duckduckgo", 0.8, Quality::Medium),
    secondary("mdn", 0.3, Quality::High),
    secondary("crates-io", 0.3, Quality::High),
];

/// Reference material for a thing that is not broken.
pub const DOCS: &[PoolEntry] = &[
    entry("mdn", 1.2, Quality::High),
    entry("devdocs", 0.8, Quality::Low),
    secondary("bing", 0.7, Quality::Medium),
    secondary("duckduckgo", 0.7, Quality::Medium),
];

/// Literature. The primary two support date filters, which is what makes `papers` the
/// one vertical where a date bound actually changes the request.
pub const PAPERS: &[PoolEntry] = &[
    entry("arxiv", 1.1, Quality::Medium),
    entry("semantic-scholar", 1.0, Quality::Medium),
    secondary("openalex", 0.8, Quality::Medium),
    secondary("dblp", 0.7, Quality::Low),
    secondary("openreview", 0.6, Quality::Medium),
];

/// Pictures. Empty in this build: the two engines return a result shape the payload has
/// a separate `images[]` for, and porting them without that shape work would produce
/// results no caller can use. Declared so `category: images` reports an empty pool
/// rather than silently falling back to the web.
pub const IMAGES: &[PoolEntry] = &[entry("ddg-image", 1.2, Quality::Medium)];

/// Entries that exist only when a credential does.
///
/// The reference builds its pools conditionally for the same reason: an engine that cannot
/// authenticate would spend one request per query learning that, and report a failure for a
/// configuration choice. Absent is the honest state.
pub enum Key {
    Brave,
    GitHub,
}

pub struct KeyedEntry {
    pub entry: PoolEntry,
    pub key: Key,
}

pub const KEYED: &[(&str, KeyedEntry)] = &[
    (
        "general",
        KeyedEntry {
            entry: entry("brave", 1.1, Quality::Medium),
            key: Key::Brave,
        },
    ),
    (
        "code",
        KeyedEntry {
            entry: entry("github-code", 1.2, Quality::Medium),
            key: Key::GitHub,
        },
    ),
    (
        "code",
        KeyedEntry {
            entry: entry("brave", 1.0, Quality::Medium),
            key: Key::Brave,
        },
    ),
    (
        "images",
        KeyedEntry {
            entry: entry("brave-image", 1.2, Quality::Medium),
            key: Key::Brave,
        },
    ),
];

fn vertical_name(vertical: Vertical) -> &'static str {
    match vertical {
        Vertical::General => "general",
        Vertical::News => "news",
        Vertical::Code => "code",
        Vertical::Docs => "docs",
        Vertical::Papers => "papers",
        Vertical::Images => "images",
    }
}

/// The key-gated entries for a vertical that the configured credentials allow.
pub fn keyed_for(vertical: Vertical, has: impl Fn(&Key) -> bool) -> Vec<PoolEntry> {
    KEYED
        .iter()
        .filter(|(name, _)| *name == vertical_name(vertical))
        .filter(|(_, keyed)| has(&keyed.key))
        .map(|(_, keyed)| keyed.entry)
        .collect()
}

pub fn pool(vertical: Vertical) -> &'static [PoolEntry] {
    match vertical {
        Vertical::General => GENERAL,
        Vertical::News => NEWS,
        Vertical::Code => CODE,
        Vertical::Docs => DOCS,
        Vertical::Papers => PAPERS,
        Vertical::Images => IMAGES,
    }
}

/// Whether an engine belongs to a vertical at all.
pub fn includes(vertical: Vertical, engine: &str) -> bool {
    pool(vertical).iter().any(|e| e.name == engine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_vertical_has_a_pool() {
        for v in [
            Vertical::General,
            Vertical::News,
            Vertical::Code,
            Vertical::Docs,
            Vertical::Papers,
            Vertical::Images,
        ] {
            let _ = pool(v);
        }
    }

    #[test]
    fn the_general_pool_dispatches_three_engines_by_default() {
        let active: Vec<&str> = GENERAL
            .iter()
            .filter(|e| !e.opt_in)
            .map(|e| e.name)
            .collect();
        assert_eq!(active, vec!["bing", "duckduckgo", "wikipedia"]);
    }

    /// A pool may only name an engine this build has. Naming one that does not exist is
    /// a silent drop: the vertical dispatches fewer engines and nothing fails.
    #[test]
    fn no_pool_names_an_engine_that_is_not_built() {
        for (name, _) in DECLARED_NOT_BUILT {
            for vertical in [
                Vertical::General,
                Vertical::News,
                Vertical::Code,
                Vertical::Docs,
                Vertical::Papers,
            ] {
                assert!(
                    !includes(vertical, name),
                    "{name} is declared not built but {vertical:?} still names it"
                );
            }
        }
    }

    #[test]
    fn every_declared_gap_has_a_reason() {
        for (name, reason) in DECLARED_NOT_BUILT {
            assert!(!reason.is_empty(), "{name} is declared without a reason");
        }
    }

    #[test]
    fn the_news_pool_does_not_include_bing_or_wikipedia() {
        // The t01 disagreement in one assertion: routing to news is what removes the
        // general engines from the dispatch, and that is the observable difference.
        assert!(
            !includes(Vertical::News, "bing"),
            "bing_news is a different engine from bing"
        );
        assert!(!includes(Vertical::News, "wikipedia"));
        assert!(includes(Vertical::News, "bing_news"));
        assert!(includes(Vertical::News, "hn-algolia"));
        assert!(includes(Vertical::News, "lobsters"));
    }

    #[test]
    fn the_code_pool_is_not_the_general_pool() {
        for name in ["stackoverflow", "devdocs", "mdn", "crates-io"] {
            assert!(includes(Vertical::Code, name), "{name}");
        }
        assert!(!includes(Vertical::Code, "bing"));
    }

    #[test]
    fn docs_owns_its_two_reference_engines() {
        assert!(includes(Vertical::Docs, "mdn"));
        assert!(includes(Vertical::Docs, "devdocs"));
        assert!(
            !includes(Vertical::Docs, "stackoverflow"),
            "questions are code, not docs"
        );
    }

    #[test]
    fn a_secondary_engine_never_outweighs_a_primary_one() {
        for v in [
            Vertical::News,
            Vertical::Code,
            Vertical::Docs,
            Vertical::Papers,
        ] {
            let heaviest_secondary = pool(v)
                .iter()
                .filter(|e| e.secondary)
                .map(|e| e.weight)
                .fold(0.0_f64, f64::max);
            let heaviest_primary = pool(v)
                .iter()
                .filter(|e| !e.secondary)
                .map(|e| e.weight)
                .fold(0.0_f64, f64::max);
            assert!(
                heaviest_secondary < heaviest_primary,
                "{v:?}: a secondary engine must not outweigh the vertical's own"
            );
        }
    }

    #[test]
    fn the_images_pool_has_its_zero_key_engine() {
        assert_eq!(pool(Vertical::Images).len(), 1);
        assert!(includes(Vertical::Images, "ddg-image"));
    }

    #[test]
    fn the_long_tail_is_opt_in_and_reachable() {
        for name in ["mojeek", "marginalia", "mwmbl"] {
            assert!(
                includes(Vertical::General, name),
                "{name} must be in the pool"
            );
            assert!(
                GENERAL
                    .iter()
                    .find(|e| e.name == name)
                    .is_some_and(|e| e.opt_in),
                "{name} must stay opt-in: the reference measured each as unreliable by default"
            );
        }
    }

    #[test]
    fn a_key_gated_engine_appears_only_with_its_key() {
        let without = keyed_for(Vertical::General, |_| false);
        assert!(without.is_empty(), "no key, no engine");

        let with_brave = keyed_for(Vertical::General, |k| matches!(k, Key::Brave));
        assert_eq!(with_brave.len(), 1);
        assert_eq!(with_brave[0].name, "brave");

        let code_without = keyed_for(Vertical::Code, |_| false);
        assert!(code_without.is_empty());
        let code_with_github = keyed_for(Vertical::Code, |k| matches!(k, Key::GitHub));
        assert_eq!(code_with_github.len(), 1);
        assert_eq!(code_with_github[0].name, "github-code");
    }

    #[test]
    fn no_engine_appears_twice_in_one_pool() {
        for v in [
            Vertical::General,
            Vertical::News,
            Vertical::Code,
            Vertical::Docs,
            Vertical::Papers,
        ] {
            let mut names: Vec<&str> = pool(v).iter().map(|e| e.name).collect();
            let total = names.len();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), total, "{v:?} lists an engine twice");
        }
    }
}
