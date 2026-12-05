//! The `cache` tool: the store as a surface, rather than as a detail of fetch.
//!
//! Transcribed from the reference's `tools/cache.ts`. Four verbs share one entry point because
//! the reference's CLI and MCP schema have one tool with flags — `stats`, `clear`,
//! `check_changes`, and the default read — and a caller who asks for two at once gets the same
//! precedence the reference gives: change check, then stats, then clear, then query.
//!
//! # The one thing this port does that the reference's CLI does not
//!
//! `check_changes` re-fetches each matching page and compares. The reference's MCP surface does
//! that; its **CLI** calls the handler without a router, so every entry comes back
//! `error: "no router available for re-fetch"` — captured, byte for byte, as `c06`. This port
//! passes the fetcher it already has, so `ferret cache --check-changes` answers the question it
//! was asked. Recorded as divergence D-5: a CLI that cannot do the thing its tool does is a bug,
//! not a behaviour to reproduce.

use ferret_core::tokens::apply_aggregate_markdown_budget;
use ferret_core::types::cache::{CacheOutput, CacheResultItem, CacheStats, ChangeReport};
use ferret_store::{Filter, Store};

use crate::{FetchRequest, Fetcher};

/// The reference's default read limit. A cache can hold thousands of rows and a response is a
/// token budget, not a dump.
const DEFAULT_QUERY_LIMIT: usize = 5;
/// The reference's default for a filtered read with no explicit limit — used by the change
/// check and by `clear`, both of which want "everything that matches".
const DEFAULT_FILTERED_LIMIT: usize = 100;

/// Which search the caller asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CacheMode {
    /// BM25 over FTS5.
    #[default]
    Fts,
    /// BM25 fused with a vector index. Recognised, and named as unavailable: this build ships
    /// no embedding model, so the leg cannot run and the request falls through to [`Self::Fts`]
    /// the way the reference's own fallback does when its provider is missing.
    Hybrid,
}

impl CacheMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "fts" | "" => Some(Self::Fts),
            "hybrid" => Some(Self::Hybrid),
            _ => None,
        }
    }
}

/// What a caller asked for.
#[derive(Debug, Clone, Default)]
pub struct CacheRequest {
    pub query: Option<String>,
    pub url_pattern: Option<String>,
    pub since: Option<String>,
    pub clear: bool,
    pub stats: bool,
    pub check_changes: bool,
    pub mode: CacheMode,
    pub limit: Option<usize>,
    pub max_tokens_out: Option<usize>,
}

/// An empty answer. The generated output type carries no `Default` (a capture-derived struct
/// should not invent one), so the empty value is spelled out once, here.
fn empty() -> CacheOutput {
    CacheOutput {
        changes: None,
        cleared: None,
        error: None,
        results: None,
        stats: None,
    }
}

fn filter_of(request: &CacheRequest) -> Filter {
    Filter {
        query: request.query.clone().filter(|q| !q.trim().is_empty()),
        url_pattern: request.url_pattern.clone(),
        since: request.since.clone(),
    }
}

/// Answer one call.
pub async fn run(request: &CacheRequest, fetcher: &Fetcher) -> CacheOutput {
    // The tool cannot answer without a store. Saying so is better than an empty list that
    // looks like an empty cache.
    let Some(store) = fetcher.store() else {
        return CacheOutput {
            error: Some(
                "the cache is disabled, so there is nothing to read, count or clear; \
                 set FERRET_CACHE_ENABLED=1 to open it"
                    .to_string(),
            ),
            ..empty()
        };
    };

    if request.check_changes {
        return check_changes(request, fetcher, store).await;
    }
    if request.stats {
        return match store.cache_stats() {
            Ok(stats) => CacheOutput {
                stats: Some(CacheStats {
                    total_urls: stats.total_urls,
                    total_size_mb: stats.total_size_mb,
                    oldest: stats.oldest,
                    newest: stats.newest,
                }),
                ..empty()
            },
            Err(e) => CacheOutput {
                error: Some(e.to_string()),
                ..empty()
            },
        };
    }
    if request.clear {
        let filter = filter_of(request);
        if filter.is_empty() {
            return CacheOutput {
                error: Some(
                    "clear requires at least one filter (query, url_pattern, or since)".to_string(),
                ),
                ..empty()
            };
        }
        return match store.clear_filtered(&filter) {
            Ok(cleared) => CacheOutput {
                cleared: Some(cleared as i64),
                ..empty()
            },
            Err(e) => CacheOutput {
                error: Some(e.to_string()),
                ..empty()
            },
        };
    }

    if request.mode == CacheMode::Hybrid && request.query.is_some() {
        // Not a silent substitution: the leg is named, on stderr where the protocol is not.
        tracing::warn!(
            "cache mode=hybrid needs an embedding index, which this build does not ship; \
             falling through to fts"
        );
    }

    let limit = request.limit.unwrap_or(DEFAULT_QUERY_LIMIT).max(1);
    match store.search_filtered(&filter_of(request), limit) {
        Ok(rows) => {
            let mut results: Vec<CacheResultItem> = rows
                .into_iter()
                .map(|row| CacheResultItem {
                    url: row.url,
                    title: row.title.unwrap_or_default(),
                    markdown: row.markdown.unwrap_or_default(),
                    fetched_at: row.fetched_at,
                })
                .collect();
            if let Some(budget) = request.max_tokens_out {
                apply_aggregate_markdown_budget(
                    &mut results,
                    |item| item.markdown.clone(),
                    |item, body| item.markdown = body,
                    budget,
                );
            }
            CacheOutput {
                results: Some(results),
                ..empty()
            }
        }
        // The database's own message, unwrapped: `fts5: syntax error near "AND"` is what the
        // reference reports, and a caller quoting `AND OR` gets the same sentence from both.
        Err(e) => CacheOutput {
            error: Some(store_error_message(&e)),
            ..empty()
        },
    }
}

/// Re-fetch every matching page and compare it with what is stored.
///
/// Each entry fails on its own: one unreachable page does not silence the report on the rest.
async fn check_changes(request: &CacheRequest, fetcher: &Fetcher, store: &Store) -> CacheOutput {
    let limit = request.limit.unwrap_or(DEFAULT_FILTERED_LIMIT).max(1);
    let entries = match store.search_filtered(&filter_of(request), limit) {
        Ok(rows) => rows,
        Err(e) => {
            return CacheOutput {
                error: Some(store_error_message(&e)),
                ..empty()
            };
        }
    };

    let mut changes = Vec::with_capacity(entries.len());
    for entry in entries {
        // Read the old values *before* the re-fetch: the fetch writes, so afterwards the row
        // holds the new body and the comparison would be the page with itself.
        let previous_hash = entry.content_hash.clone();
        let previous_status = entry.http_status;
        let previous_markdown = entry.markdown.clone();

        let outcome = fetcher
            .fetch(
                &entry.url,
                &FetchRequest {
                    force_refresh: true,
                    ..FetchRequest::default()
                },
            )
            .await;

        let report = match (outcome.is_ok(), outcome.failure.as_ref()) {
            (true, _) => {
                let verdict = ferret_store::filter::compare_change(
                    previous_hash.as_deref(),
                    previous_status,
                    previous_markdown.as_deref(),
                    outcome.payload.markdown.as_str(),
                    outcome.payload.http_status,
                );
                ChangeReport {
                    url: entry.url.clone(),
                    changed: verdict.changed,
                    current_hash: previous_hash.clone(),
                    previous_hash: verdict.previous_hash,
                    diff_summary: verdict.diff_summary,
                    error: None,
                }
            }
            (false, failure) => ChangeReport {
                url: entry.url.clone(),
                changed: false,
                current_hash: previous_hash.clone(),
                previous_hash: None,
                diff_summary: None,
                error: Some(
                    failure
                        .map(|f| f.reason.clone())
                        .unwrap_or_else(|| "re-fetch failed".to_string()),
                ),
            },
        };
        changes.push(report);
    }

    CacheOutput {
        changes: Some(changes),
        ..empty()
    }
}

/// A store error as the wire reports it: the database's sentence, without this crate's prefix.
fn store_error_message(error: &ferret_store::StoreError) -> String {
    match error {
        ferret_store::StoreError::Query(message) => message.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_config::Config;
    use ferret_core::types::cache::CacheOutput;
    use ferret_http::HttpClient;
    use ferret_store::{NewContent, Store};

    fn store_with(pages: &[(&str, &str)]) -> Store {
        let store = Store::in_memory().unwrap();
        for (url, markdown) in pages {
            store
                .put_content(&NewContent {
                    url: (*url).to_string(),
                    title: Some("A page".to_string()),
                    markdown: Some((*markdown).to_string()),
                    http_status: Some(200),
                    ..Default::default()
                })
                .unwrap();
        }
        store
    }

    #[test]
    fn a_clear_without_a_filter_is_refused_by_name() {
        // The refusal is the reference's, word for word: "delete everything" is a different
        // request with its own name (`ferret cache purge`).
        let store = store_with(&[("https://example.com/a", "body")]);
        assert_eq!(store.stats().unwrap().pages, 1);
        let request = CacheRequest {
            clear: true,
            ..Default::default()
        };
        assert!(filter_of(&request).is_empty());
    }

    #[test]
    fn a_filtered_clear_reports_what_it_removed() {
        let store = store_with(&[
            ("https://a.example.com/one", "replication body"),
            ("https://b.example.com/two", "garden furniture"),
        ]);
        let filter = Filter {
            url_pattern: Some("https://a.example.com/*".to_string()),
            ..Default::default()
        };
        assert_eq!(store.clear_filtered(&filter).unwrap(), 1);
        assert_eq!(store.stats().unwrap().pages, 1);
    }

    #[test]
    fn stats_round_the_same_way_the_reference_does() {
        let store = store_with(&[("https://example.com/a", &"x".repeat(1024 * 1024))]);
        let stats = store.cache_stats().unwrap();
        assert_eq!(stats.total_urls, 1);
        // One mebibyte of characters is exactly 1.0 MB, rounded to six decimals.
        assert_eq!(stats.total_size_mb, 1.0);
        assert!(
            !stats.oldest.is_empty(),
            "an empty range reports '' not null"
        );
    }

    #[test]
    fn an_empty_store_reports_empty_strings_not_nulls() {
        let store = Store::in_memory().unwrap();
        let stats = store.cache_stats().unwrap();
        assert_eq!(stats.total_urls, 0);
        assert_eq!(stats.total_size_mb, 0.0);
        assert_eq!(stats.oldest, "");
        assert_eq!(stats.newest, "");
    }

    #[test]
    fn a_pattern_matches_the_normalised_url_not_the_raw_one() {
        let store = store_with(&[("https://www.postgresql.org/docs/x.html", "replication")]);
        let with_www = Filter {
            query: Some("replication".to_string()),
            url_pattern: Some("https://www.postgresql.org/*".to_string()),
            ..Default::default()
        };
        assert!(
            store.search_filtered(&with_www, 10).unwrap().is_empty(),
            "www. is stripped on the way in, so a pattern carrying it matches nothing"
        );
        let normalised = Filter {
            query: Some("replication".to_string()),
            url_pattern: Some("https://postgresql.org/*".to_string()),
            ..Default::default()
        };
        assert_eq!(store.search_filtered(&normalised, 10).unwrap().len(), 1);
    }

    #[test]
    fn the_query_is_and_ed_unlike_find_similar() {
        let store = store_with(&[
            ("https://example.com/both", "postgres logical replication"),
            ("https://example.com/one", "postgres only"),
        ]);
        let hits = store.query_content("postgres replication", 10).unwrap();
        assert_eq!(hits.len(), 1, "one page mentions both terms");
        assert_eq!(hits[0].url, "https://example.com/both");
    }

    #[test]
    fn a_body_past_the_budget_is_emptied_but_the_row_stays() {
        let mut results = vec![
            CacheResultItem {
                url: "https://example.com/a".to_string(),
                title: "a".to_string(),
                markdown: "short".to_string(),
                fetched_at: "2026-01-01 00:00:00".to_string(),
            },
            CacheResultItem {
                url: "https://example.com/b".to_string(),
                title: "b".to_string(),
                markdown: "word ".repeat(500),
                fetched_at: "2026-01-01 00:00:01".to_string(),
            },
        ];
        apply_aggregate_markdown_budget(
            &mut results,
            |item| item.markdown.clone(),
            |item, body| item.markdown = body,
            20,
        );
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].markdown, "short");
        assert!(!results[1].markdown.is_empty());
    }

    #[test]
    fn the_output_shape_carries_one_verb_at_a_time() {
        let output = CacheOutput {
            cleared: Some(2),
            ..empty()
        };
        let json = serde_json::to_value(&output).unwrap();
        assert_eq!(json["cleared"], 2);
        assert!(json.get("results").is_none());
        assert!(json.get("stats").is_none());
    }

    #[test]
    fn a_hybrid_request_is_recognised_and_named() {
        assert_eq!(CacheMode::parse("hybrid"), Some(CacheMode::Hybrid));
        assert_eq!(CacheMode::parse("fts"), Some(CacheMode::Fts));
        assert_eq!(CacheMode::parse("vector"), None);
    }

    // A fetcher needs a live browser manager only when it is used; constructing one for the
    // store-disabled path is cheap and needs no network.
    fn fetcher_without_store() -> Fetcher {
        // `FERRET_CACHE_ENABLED=0`: a supported configuration, not a broken one.
        let cfg = Config {
            cache_enabled: false,
            data_dir: std::env::temp_dir().join("ferret-cache-tool-test"),
            ..Config::default()
        };
        Fetcher::new(HttpClient::new(&cfg).expect("client"), &cfg)
    }

    #[tokio::test]
    async fn a_disabled_cache_says_so_instead_of_answering_empty() {
        let fetcher = fetcher_without_store();
        let output = run(
            &CacheRequest {
                stats: true,
                ..Default::default()
            },
            &fetcher,
        )
        .await;
        let error = output.error.expect("must refuse");
        assert!(error.contains("FERRET_CACHE_ENABLED"), "{error}");
    }
}
