//! The `cache` tool: the store as a surface, rather than as a detail of fetch.
//!
//! Four verbs share one entry point, because the tool schema is one tool with flags, and a response
//! carries **exactly one** of `results`, `stats`, `cleared` or `changes` — or an `error`. Which one a
//! caller gets is the precedence in [`Verb::of`]; the rest is `docs/spec/cache-tool.md`.
//!
//! # The one thing this port does that the reference's CLI does not
//!
//! `check_changes` re-fetches each matching page and compares. The reference's MCP surface does that;
//! its **CLI** calls the handler without a router, so every entry comes back
//! `error: "no router available for re-fetch"` — captured byte for byte as `c06`. This port passes the
//! fetcher it already has, so `ferret cache --check-changes` answers the question it was asked.
//! Divergence `D-5`: a CLI that cannot do the thing its own tool does is a bug, not a behaviour to
//! reproduce.

use ferret_core::tokens::apply_aggregate_markdown_budget;
use ferret_core::types::cache::{CacheOutput, CacheResultItem, CacheStats, ChangeReport};
use ferret_store::{Filter, Store};

use crate::{FetchRequest, Fetcher};

/// The default read limit. A cache holds thousands of rows and a response is a token budget, not a
/// dump.
const DEFAULT_QUERY_LIMIT: usize = 5;
/// The default for a filtered pass that wants "everything that matches" — the change check. `clear`
/// takes no limit at all: it removes what the filter selected, or it is refused.
const DEFAULT_FILTERED_LIMIT: usize = 100;

/// Which search the caller asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CacheMode {
    /// BM25 over the full-text index.
    #[default]
    Fts,
    /// BM25 fused with a vector index. Recognised and named as unavailable: this build ships no
    /// embedding model, so the leg cannot run and the request falls through to [`Self::Fts`] — which
    /// is what the reference's own fallback does when its provider is missing.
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

/// Which verb a request asks for. The order of the tests is the precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verb {
    CheckChanges,
    Stats,
    Clear,
    Read,
}

impl Verb {
    fn of(request: &CacheRequest) -> Verb {
        if request.check_changes {
            Verb::CheckChanges
        } else if request.stats {
            Verb::Stats
        } else if request.clear {
            Verb::Clear
        } else {
            Verb::Read
        }
    }
}

/// The empty answer. The generated output type carries no `Default` — a capture-derived struct should
/// not invent one — so the empty value is spelled out once, and each verb fills one field of it.
fn empty() -> CacheOutput {
    CacheOutput {
        changes: None,
        cleared: None,
        error: None,
        results: None,
        stats: None,
    }
}

fn failed(message: impl Into<String>) -> CacheOutput {
    CacheOutput {
        error: Some(message.into()),
        ..empty()
    }
}

fn with_results(results: Vec<CacheResultItem>) -> CacheOutput {
    CacheOutput {
        results: Some(results),
        ..empty()
    }
}

fn with_stats(stats: CacheStats) -> CacheOutput {
    CacheOutput {
        stats: Some(stats),
        ..empty()
    }
}

fn with_cleared(cleared: usize) -> CacheOutput {
    CacheOutput {
        cleared: Some(cleared as i64),
        ..empty()
    }
}

fn with_changes(changes: Vec<ChangeReport>) -> CacheOutput {
    CacheOutput {
        changes: Some(changes),
        ..empty()
    }
}

fn filter_of(request: &CacheRequest) -> Filter {
    Filter {
        query: request
            .query
            .clone()
            .filter(|query| !query.trim().is_empty()),
        url_pattern: request.url_pattern.clone(),
        since: request.since.clone(),
    }
}

/// Answer one call.
pub async fn run(request: &CacheRequest, fetcher: &Fetcher) -> CacheOutput {
    // The tool cannot answer without a store. Saying so is better than an empty list that looks like
    // an empty cache.
    let Some(store) = fetcher.store() else {
        return failed(
            "the cache is disabled, so there is nothing to read, count or clear; \
             set FERRET_CACHE_ENABLED=1 to open it",
        );
    };

    match Verb::of(request) {
        Verb::CheckChanges => check_changes(request, fetcher, store).await,
        Verb::Stats => stats(store),
        Verb::Clear => clear(request, store),
        Verb::Read => read(request, store),
    }
}

fn stats(store: &Store) -> CacheOutput {
    match store.cache_stats() {
        Ok(stats) => with_stats(CacheStats {
            total_urls: stats.total_urls,
            total_size_mb: stats.total_size_mb,
            oldest: stats.oldest,
            newest: stats.newest,
        }),
        Err(error) => failed(error.to_string()),
    }
}

/// Delete what the filter selects. An unfiltered clear is refused by name: "delete everything" is a
/// different request with its own name, so it has to be asked for differently.
fn clear(request: &CacheRequest, store: &Store) -> CacheOutput {
    let filter = filter_of(request);
    if filter.is_empty() {
        return failed("clear requires at least one filter (query, url_pattern, or since)");
    }
    match store.clear_filtered(&filter) {
        Ok(cleared) => with_cleared(cleared),
        Err(error) => failed(error.to_string()),
    }
}

fn read(request: &CacheRequest, store: &Store) -> CacheOutput {
    if request.mode == CacheMode::Hybrid && request.query.is_some() {
        // Not a silent substitution: the leg is named, on stderr, where the protocol is not.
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
            with_results(results)
        }
        // The database's own message, unwrapped: `fts5: syntax error near "AND"` is what the
        // reference reports, and a caller quoting `AND OR` gets the same sentence from both.
        Err(error) => failed(store_error_message(&error)),
    }
}

/// Re-fetch every matching page and compare it with what is stored.
///
/// Each entry fails on its own: one unreachable page does not silence the report on the rest.
async fn check_changes(request: &CacheRequest, fetcher: &Fetcher, store: &Store) -> CacheOutput {
    let limit = request.limit.unwrap_or(DEFAULT_FILTERED_LIMIT).max(1);
    let entries = match store.search_filtered(&filter_of(request), limit) {
        Ok(rows) => rows,
        Err(error) => return failed(store_error_message(&error)),
    };

    let mut changes = Vec::with_capacity(entries.len());
    for entry in entries {
        // The old values are read *before* the re-fetch: a fetch writes, so afterwards the row holds
        // the new body and the comparison would be the page with itself.
        let previous_hash = entry.content_hash.clone();
        let previous_status = entry.http_status;
        let previous_markdown = entry.markdown.clone();

        let outcome = fetcher
            .fetch(
                &entry.url,
                &FetchRequest {
                    // A cached answer would compare the page with itself just as surely.
                    force_refresh: true,
                    ..FetchRequest::default()
                },
            )
            .await;

        changes.push(match (outcome.is_ok(), outcome.failure.as_ref()) {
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
                    // The hash the store *held*, which is the previous body's, not the one just
                    // fetched — the field is named for what the store has, not for what arrived.
                    current_hash: previous_hash,
                    previous_hash: verdict.previous_hash,
                    diff_summary: verdict.diff_summary,
                    error: None,
                }
            }
            // `changed: false` here means no comparison happened, not that the page is unchanged;
            // the error is the only thing that distinguishes the two.
            (false, failure) => ChangeReport {
                url: entry.url.clone(),
                changed: false,
                current_hash: previous_hash,
                previous_hash: None,
                diff_summary: None,
                error: Some(
                    failure
                        .map(|failure| failure.reason.clone())
                        .unwrap_or_else(|| "re-fetch failed".to_string()),
                ),
            },
        });
    }

    with_changes(changes)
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
    use ferret_http::HttpClient;

    fn request() -> CacheRequest {
        CacheRequest::default()
    }

    #[test]
    fn the_precedence_is_the_verb_table() {
        assert_eq!(Verb::of(&request()), Verb::Read);
        assert_eq!(
            Verb::of(&CacheRequest {
                clear: true,
                ..request()
            }),
            Verb::Clear
        );
        assert_eq!(
            Verb::of(&CacheRequest {
                clear: true,
                stats: true,
                ..request()
            }),
            Verb::Stats
        );
        assert_eq!(
            Verb::of(&CacheRequest {
                clear: true,
                stats: true,
                check_changes: true,
                ..request()
            }),
            Verb::CheckChanges
        );
    }

    #[test]
    fn an_answer_carries_one_verb_at_a_time() {
        let json = serde_json::to_value(with_cleared(2)).unwrap();
        assert_eq!(json["cleared"], 2);
        assert!(json.get("results").is_none());
        assert!(json.get("stats").is_none());
        assert!(json.get("changes").is_none());

        let json = serde_json::to_value(failed("no")).unwrap();
        assert_eq!(json["error"], "no");
        assert!(json.get("cleared").is_none());
    }

    #[test]
    fn a_hybrid_request_is_recognised_and_named() {
        assert_eq!(CacheMode::parse("hybrid"), Some(CacheMode::Hybrid));
        assert_eq!(CacheMode::parse("fts"), Some(CacheMode::Fts));
        assert_eq!(CacheMode::parse(""), Some(CacheMode::Fts));
        assert_eq!(CacheMode::parse("vector"), None);
    }

    #[test]
    fn an_empty_query_is_not_a_filter() {
        let filter = filter_of(&CacheRequest {
            query: Some("   ".to_string()),
            ..request()
        });
        assert!(filter.is_empty(), "whitespace is not a narrow");
    }

    // A fetcher needs a live browser manager only when it is used; constructing one for the
    // store-disabled path is cheap and needs no network.
    fn fetcher_without_store() -> Fetcher {
        let config = Config {
            cache_enabled: false,
            data_dir: std::env::temp_dir().join("ferret-cache-tool-test"),
            ..Config::default()
        };
        Fetcher::new(HttpClient::new(&config).expect("client"), &config)
    }

    #[tokio::test]
    async fn a_disabled_cache_says_so_instead_of_answering_empty() {
        let output = run(
            &CacheRequest {
                stats: true,
                ..request()
            },
            &fetcher_without_store(),
        )
        .await;
        let error = output.error.expect("must refuse");
        assert!(error.contains("FERRET_CACHE_ENABLED"), "{error}");
    }
}
