//! Weighted reciprocal-rank fusion, plus the score decomposition that makes the
//! result explainable.
//!
//! Fusion is the only place that decides ordering. Everything upstream produces
//! per-engine lists; everything downstream consumes one ranked list with a
//! per-result score a caller can audit. Keeping it a pure function over lists is
//! what allows the ranking behaviour to be tested without a network.

use std::collections::{BTreeMap, BTreeSet};

use ferret_core::search::{EvidenceComponents, EvidenceScore, SearchResultItem};

use crate::engine::RawResult;
use crate::score::{domain_quality, lexical_alignment, recency_multiplier};

/// Standard RRF constant. 60 is the value the reference uses and the value the
/// literature uses; changing it changes ordering in ways that are hard to reason
/// about, so it is a constant rather than a knob.
pub const RRF_K: u32 = 60;

/// One engine's contribution to fusion.
#[derive(Debug, Clone)]
pub struct EngineList<'a> {
    pub engine: &'a str,
    /// Effective weight: declared weight shaped by quality tier.
    pub weight: f64,
    pub results: &'a [RawResult],
}

/// A fused result and the engines that put it there.
#[derive(Debug, Clone)]
pub struct Fused {
    pub item: SearchResultItem,
    /// Every engine that returned this URL. Drives `engines_used`.
    pub engines: BTreeSet<String>,
}

/// Merge per-engine lists into one ranked list.
///
/// Duplicates are collapsed on the URL after fragment removal, which is the only
/// normalisation applied: canonicalising more aggressively (lowercasing paths,
/// dropping tracking parameters) would merge genuinely different pages.
pub fn fuse(lists: &[EngineList<'_>], query: &str) -> Vec<Fused> {
    struct Acc {
        base: f64,
        engines: BTreeSet<String>,
        representative: RawResult,
    }

    let mut acc: BTreeMap<String, Acc> = BTreeMap::new();

    for list in lists {
        for (index, raw) in list.results.iter().enumerate() {
            let key = dedup_key(&raw.url);
            let rank = (index as u32) + 1;
            let contribution = list.weight / (RRF_K + rank) as f64;

            acc.entry(key)
                .and_modify(|a| {
                    a.base += contribution;
                    a.engines.insert(list.engine.to_string());
                    // Prefer the earliest-ranked representation: a result an engine
                    // ranked first usually carries the better snippet.
                    if rank < a.representative.rank {
                        a.representative = raw.clone();
                    }
                })
                .or_insert_with(|| Acc {
                    base: contribution,
                    engines: BTreeSet::from([list.engine.to_string()]),
                    representative: raw.clone(),
                });
        }
    }

    if acc.is_empty() {
        return Vec::new();
    }

    // Score every entry, then normalise so the best result is 1.0. Normalisation
    // is what makes `final` comparable across queries; the raw `base_rrf` is kept
    // in the components so the pre-normalised ordering stays auditable.
    let mut scored: Vec<(String, Acc, f64, f64, f64, f64)> = acc
        .into_iter()
        .map(|(key, a)| {
            let dq = domain_quality(&a.representative.url);
            let la = lexical_alignment(query, &a.representative.title, &a.representative.snippet);
            let rec = recency_multiplier(a.representative.published_date.as_deref());
            let final_score = a.base * dq * (0.5 + 0.5 * la) * rec;
            (key, a, dq, la, rec, final_score)
        })
        .collect();

    let max = scored
        .iter()
        .map(|(_, _, _, _, _, f)| *f)
        .fold(0.0_f64, f64::max);

    // Order before constructing, so `Fused` carries no sort key.
    scored.sort_by(|(ka, _, _, _, _, fa), (kb, _, _, _, _, fb)| {
        fb.partial_cmp(fa)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| ka.cmp(kb))
    });

    scored
        .drain(..)
        .map(|(_key, a, dq, la, rec, final_score)| {
            let normalised = if max > 0.0 {
                (final_score / max).min(1.0)
            } else {
                0.0
            };
            let consensus = a.engines.len() as u32;
            Fused {
                engines: a.engines,
                item: SearchResultItem {
                    title: a.representative.title,
                    url: a.representative.url,
                    snippet: a.representative.snippet,
                    relevance_score: normalised,
                    evidence_score: EvidenceScore {
                        components: EvidenceComponents {
                            base_rrf: a.base,
                            context_cosine: 0.0,
                            cross_encoder: None,
                            domain_quality: dq,
                            engine_consensus: consensus,
                            lexical_alignment: la,
                            rare_terms: 1.0,
                            recency_boost: rec,
                        },
                        explanation: explain(a.base, dq, la, consensus, rec),
                        r#final: normalised,
                    },
                    published_date: a.representative.published_date,
                    freshness_signal: None,
                    content_from_snippet: None,
                    content_truncated: None,
                    markdown_content: None,
                    fetch_failed: None,
                    // Fresh from the engines; a cache replay fills these in.
                    cached_at: None,
                    image_url: a.representative.image_url.clone(),
                    image_alt: None,
                    thumbnail_url: a.representative.thumbnail_url.clone(),
                    width: a.representative.width,
                    height: a.representative.height,
                },
            }
        })
        .collect()
}

/// The reference's explanation format, reproduced so a caller reading both
/// implementations sees the same string.
fn explain(base: f64, domain: f64, lexical: f64, consensus: u32, recency: f64) -> String {
    let mut parts = vec![
        format!("base={base:.3}"),
        format!("domain={domain:.2}"),
        format!("lex={lexical:.2}"),
    ];
    if (recency - 1.0).abs() > f64::EPSILON {
        parts.push(format!("recency={recency:.2}"));
    }
    parts.push(format!("engines={consensus}"));
    parts.join(", ")
}

/// Deduplicate on the URL with the fragment dropped and the host lowercased.
fn dedup_key(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut parsed) => {
            parsed.set_fragment(None);
            let mut s = parsed.to_string();
            if s.ends_with('/') && parsed.path() != "/" {
                s.pop();
            }
            s
        }
        Err(_) => url.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(title: &str, url: &str, rank: u32) -> RawResult {
        RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url: url.to_string(),
            snippet: format!("about {title}"),
            published_date: None,
            rank,
        }
    }

    #[test]
    fn a_url_in_two_engines_outranks_one_in_one() {
        let a = vec![raw("One", "https://a.example/x", 1)];
        let b = vec![raw("Shared", "https://shared.example/y", 2)];
        let c = vec![
            raw("Other", "https://c.example/z", 1),
            raw("Shared", "https://shared.example/y", 2),
        ];

        let fused = fuse(
            &[
                EngineList {
                    engine: "a",
                    weight: 1.0,
                    results: &a,
                },
                EngineList {
                    engine: "b",
                    weight: 1.0,
                    results: &b,
                },
                EngineList {
                    engine: "c",
                    weight: 1.0,
                    results: &c,
                },
            ],
            "anything",
        );

        assert_eq!(fused[0].item.url, "https://shared.example/y");
        assert_eq!(fused[0].engines.len(), 2, "two engines put it there");
    }

    #[test]
    fn a_heavier_engine_contributes_more() {
        let list = vec![raw("Same", "https://x.example/1", 1)];
        let light = fuse(
            &[EngineList {
                engine: "a",
                weight: 0.5,
                results: &list,
            }],
            "x",
        );
        let heavy = fuse(
            &[EngineList {
                engine: "a",
                weight: 1.5,
                results: &list,
            }],
            "x",
        );
        assert!(
            heavy[0].item.evidence_score.components.base_rrf
                > light[0].item.evidence_score.components.base_rrf
        );
    }

    #[test]
    fn the_top_score_is_one_and_nothing_exceeds_it() {
        let a = vec![
            raw("A", "https://a.example/1", 1),
            raw("B", "https://b.example/1", 2),
        ];
        let fused = fuse(
            &[EngineList {
                engine: "e",
                weight: 1.0,
                results: &a,
            }],
            "a",
        );
        assert!((fused[0].item.evidence_score.r#final - 1.0).abs() < 1e-9);
        for f in &fused {
            assert!(f.item.evidence_score.r#final <= 1.0);
        }
    }

    #[test]
    fn every_result_carries_its_decomposition() {
        let a = vec![raw("A", "https://a.example/1", 1)];
        let fused = fuse(
            &[EngineList {
                engine: "e",
                weight: 1.0,
                results: &a,
            }],
            "a",
        );
        let c = &fused[0].item.evidence_score.components;
        assert!(c.base_rrf > 0.0);
        assert!(c.domain_quality > 0.0);
        assert!(c.engine_consensus >= 1);
        assert!(fused[0].item.evidence_score.explanation.contains("base="));
        assert!(
            fused[0]
                .item
                .evidence_score
                .explanation
                .contains("engines=")
        );
    }

    #[test]
    fn the_same_url_from_one_engine_twice_is_counted_once() {
        let list = vec![
            raw("A", "https://a.example/p", 1),
            raw("A again", "https://a.example/p#frag", 2),
        ];
        let fused = fuse(
            &[EngineList {
                engine: "e",
                weight: 1.0,
                results: &list,
            }],
            "a",
        );
        assert_eq!(fused.len(), 1, "fragment-only difference is the same page");
        assert_eq!(fused[0].engines.len(), 1);
    }

    #[test]
    fn empty_input_fuses_to_nothing() {
        assert!(fuse(&[], "x").is_empty());
    }

    #[test]
    fn ordering_is_deterministic_for_ties() {
        let a = vec![
            raw("A", "https://a.example/1", 1),
            raw("B", "https://b.example/1", 2),
        ];
        let first = fuse(
            &[EngineList {
                engine: "e",
                weight: 1.0,
                results: &a,
            }],
            "zzz",
        );
        let second = fuse(
            &[EngineList {
                engine: "e",
                weight: 1.0,
                results: &a,
            }],
            "zzz",
        );
        let urls: Vec<_> = first.iter().map(|f| f.item.url.clone()).collect();
        let urls2: Vec<_> = second.iter().map(|f| f.item.url.clone()).collect();
        assert_eq!(urls, urls2);
    }
}
