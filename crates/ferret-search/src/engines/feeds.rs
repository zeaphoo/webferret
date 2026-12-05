//! Discussion feeds: Hacker News and Lobsters.
//!
//! Both answer with a story list, both carry a real publication time, and both are what
//! the `news` pool uses for "what is being said about this right now".
//!
//! Grouped in one file because they share a payload shape and a mapping — story title,
//! story URL, score-and-comments snippet when there is no description — not because they
//! are the same engine. Every adapter is still its own type with its own name.

use std::time::Duration;

use serde_json::Value;

use super::json::{as_f64, as_str, as_u64, epoch_seconds_to_iso, iso_to_epoch_seconds, truncate};
use crate::client::{ClientError, EngineClient};
use crate::engine::{Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult};

/// The reference's snippet cap. Long enough to hold a HN `story_text` opening, short
/// enough that ten of them do not dominate the ranking budget.
const SNIPPET_LIMIT: usize = 200;

pub struct HnAlgoliaEngine {
    client: EngineClient,
    timeout: Duration,
}

impl HnAlgoliaEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

impl std::fmt::Debug for HnAlgoliaEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HnAlgoliaEngine")
    }
}

impl Engine for HnAlgoliaEngine {
    fn name(&self) -> &'static str {
        "hn-algolia"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let mut url = format!(
                "https://hn.algolia.com/api/v1/search?query={}&hitsPerPage={}&tags=story",
                encode(&query.query),
                query.max_results
            );
            // The API's own filter syntax: epoch seconds, inclusive.
            let mut filters: Vec<String> = Vec::new();
            if let Some(epoch) = query.from_date.as_deref().and_then(iso_to_epoch_seconds) {
                filters.push(format!("created_at_i>{epoch}"));
            }
            if let Some(epoch) = query.to_date.as_deref().and_then(iso_to_epoch_seconds) {
                filters.push(format!("created_at_i<{epoch}"));
            }
            if !filters.is_empty() {
                url.push_str(&format!("&numericFilters={}", encode(&filters.join(","))));
            }

            let response = match self
                .client
                .get(&url, &[("Accept", "application/json")])
                .await
            {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "hn-algolia did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("hn-algolia: {message}")));
                }
            };
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "hn-algolia returned HTTP {}",
                    response.status
                )));
            }
            let payload: Value = serde_json::from_str(&response.body)
                .map_err(|e| EngineFailure::Error(format!("hn-algolia payload: {e}")))?;
            Ok(parse_hits(&payload, query.max_results))
        })
    }
}

pub fn parse_hits(payload: &Value, max: usize) -> Vec<RawResult> {
    let hits = payload
        .get("hits")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let total = hits.len().max(1);
    let mut out = Vec::new();
    for (i, hit) in hits.iter().take(max).enumerate() {
        let Some(title) = as_str(hit.get("title").unwrap_or(&Value::Null)) else {
            continue;
        };
        let object_id = as_str(hit.get("objectID").unwrap_or(&Value::Null));
        let url = as_str(hit.get("url").unwrap_or(&Value::Null))
            .map(str::to_string)
            .or_else(|| object_id.map(|id| format!("https://news.ycombinator.com/item?id={id}")));
        let Some(url) = url else { continue };

        let points = as_u64(hit.get("points").unwrap_or(&Value::Null)).unwrap_or(0);
        let comments = as_u64(hit.get("num_comments").unwrap_or(&Value::Null)).unwrap_or(0);
        let snippet = match as_str(hit.get("story_text").unwrap_or(&Value::Null)) {
            Some(text) => truncate(text, SNIPPET_LIMIT),
            None => format!("{points} points · {comments} comments"),
        };
        let published_date = as_u64(hit.get("created_at_i").unwrap_or(&Value::Null))
            .and_then(|s| epoch_seconds_to_iso(s as i64));

        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url,
            snippet,
            published_date,
            rank: (i + 1) as u32,
        });
        let _ = total;
    }
    out
}

pub struct LobstersEngine {
    client: EngineClient,
    timeout: Duration,
}

impl LobstersEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

impl std::fmt::Debug for LobstersEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LobstersEngine")
    }
}

impl Engine for LobstersEngine {
    fn name(&self) -> &'static str {
        "lobsters"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = format!(
                "https://lobste.rs/search.json?q={}&what=stories&order=relevance",
                encode(&query.query)
            );
            let response = match self
                .client
                .get(&url, &[("Accept", "application/json")])
                .await
            {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "lobsters did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("lobsters: {message}")));
                }
            };
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "lobsters returned HTTP {}",
                    response.status
                )));
            }
            let payload: Value = serde_json::from_str(&response.body)
                .map_err(|e| EngineFailure::Error(format!("lobsters payload: {e}")))?;
            Ok(parse_stories(&payload, query))
        })
    }
}

/// Lobsters has answered with a bare array and with an object wrapping one; both are
/// accepted, because the second form silently producing zero results is exactly the
/// failure that looks like "the engine had nothing".
pub fn parse_stories(payload: &Value, query: &EngineQuery) -> Vec<RawResult> {
    let stories = match payload {
        Value::Array(items) => items.as_slice(),
        Value::Object(_) => payload
            .get("stories")
            .and_then(Value::as_array)
            .or_else(|| payload.get("results").and_then(Value::as_array))
            .map(Vec::as_slice)
            .unwrap_or_default(),
        _ => &[],
    };

    let mut out = Vec::new();
    for story in stories.iter().take(query.max_results) {
        let Some(title) = as_str(story.get("title").unwrap_or(&Value::Null)) else {
            continue;
        };
        let url = as_str(story.get("url").unwrap_or(&Value::Null))
            .or_else(|| as_str(story.get("short_id_url").unwrap_or(&Value::Null)));
        let Some(url) = url else { continue };

        let score = as_f64(story.get("score").unwrap_or(&Value::Null)).unwrap_or(0.0);
        let comments = as_u64(story.get("comment_count").unwrap_or(&Value::Null)).unwrap_or(0);
        let snippet = match as_str(story.get("description").unwrap_or(&Value::Null)) {
            Some(text) => truncate(text, SNIPPET_LIMIT),
            None => format!("{score} score · {comments} comments"),
        };
        let published_date =
            as_str(story.get("created_at").unwrap_or(&Value::Null)).and_then(iso_from_rfc3339);

        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url: url.to_string(),
            snippet,
            published_date,
            rank: (out.len() + 1) as u32,
        });
    }
    if query.from_date.is_none() && query.to_date.is_none() {
        return out;
    }
    out.retain(|r| {
        let Some(date) = r.published_date.as_deref() else {
            return false;
        };
        within(date, query)
    });
    out
}

fn within(date: &str, query: &EngineQuery) -> bool {
    let day = |s: &str| s.split('T').next().unwrap_or(s).to_string();
    let d = day(date);
    let from_ok = query
        .from_date
        .as_deref()
        .is_none_or(|f| d.as_str() >= day(f).as_str());
    let to_ok = query
        .to_date
        .as_deref()
        .is_none_or(|t| d.as_str() <= day(t).as_str());
    from_ok && to_ok
}

/// `2026-01-04T09:30:00.000-05:00` and friends.
fn iso_from_rfc3339(raw: &str) -> Option<String> {
    let date = raw.split('T').next()?;
    if date.split('-').count() != 3 {
        return None;
    }
    Some(format!("{date}T00:00:00.000Z"))
}

fn encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hn_hits_map_to_results() {
        let payload: Value = serde_json::from_str(
            r#"{"hits":[
                {"objectID":"1","title":"Tokio internals","url":"https://example.com/a","points":10,"num_comments":3,"created_at_i":1767225600},
                {"objectID":"2","title":"Ask HN: something","story_text":"a long story","created_at_i":1767225601}
            ]}"#,
        )
        .unwrap();
        let results = parse_hits(&payload, 10);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].url, "https://example.com/a");
        assert_eq!(results[0].snippet, "10 points · 3 comments");
        assert_eq!(
            results[0].published_date.as_deref(),
            Some("2026-01-01T00:00:00.000Z")
        );
        // No `url` on an Ask HN story: the discussion page is the result.
        assert_eq!(results[1].url, "https://news.ycombinator.com/item?id=2");
        assert_eq!(results[1].snippet, "a long story");
        assert_eq!(results[1].rank, 2);
    }

    #[test]
    fn an_empty_hn_payload_is_an_empty_set() {
        let payload: Value = serde_json::from_str(r#"{"hits":[]}"#).unwrap();
        assert!(parse_hits(&payload, 10).is_empty());
    }

    #[test]
    fn a_hit_without_a_title_is_skipped() {
        let payload: Value =
            serde_json::from_str(r#"{"hits":[{"objectID":"1","url":"https://e.com"}]}"#).unwrap();
        assert!(parse_hits(&payload, 10).is_empty());
    }

    #[test]
    fn lobsters_accepts_both_payload_shapes() {
        let bare: Value = serde_json::from_str(
            r#"[{"title":"A story","url":"https://e.com/a","score":5,"comment_count":2,"created_at":"2026-01-02T10:00:00.000-05:00"}]"#,
        )
        .unwrap();
        let wrapped: Value = serde_json::from_str(
            r#"{"stories":[{"title":"A story","url":"https://e.com/a","score":5,"comment_count":2,"created_at":"2026-01-02T10:00:00.000-05:00"}]}"#,
        )
        .unwrap();
        let query = EngineQuery::new("story");
        assert_eq!(parse_stories(&bare, &query).len(), 1);
        assert_eq!(
            parse_stories(&wrapped, &query).len(),
            1,
            "the wrapped shape must not be silently empty"
        );
    }

    #[test]
    fn a_lobster_story_falls_back_to_its_discussion_url() {
        let payload: Value =
            serde_json::from_str(r#"[{"title":"T","short_id_url":"https://lobste.rs/s/x"}]"#)
                .unwrap();
        let results = parse_stories(&payload, &EngineQuery::new("t"));
        assert_eq!(results[0].url, "https://lobste.rs/s/x");
        assert_eq!(results[0].snippet, "0 score · 0 comments");
    }

    #[test]
    fn a_date_bound_drops_undated_stories() {
        let payload: Value = serde_json::from_str(
            r#"[{"title":"dated","url":"https://e.com/1","created_at":"2026-01-02T00:00:00Z"},
                {"title":"undated","url":"https://e.com/2"}]"#,
        )
        .unwrap();
        let mut query = EngineQuery::new("x");
        query.from_date = Some("2026-01-01".to_string());
        let results = parse_stories(&payload, &query);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "dated");
    }
}
