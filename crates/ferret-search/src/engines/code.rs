//! Code and question indexes: Stack Overflow, GitHub code, and a token-free DevDocs
//! catalogue.
//!
//! The `code` pool is the one vertical whose engines know things the web does not: an
//! accepted answer, an issue thread, an API page. They are grouped here because they are
//! the same question asked three ways.

use std::time::Duration;

use serde_json::Value;

use super::json::{as_str, as_u64, epoch_seconds_to_iso, strip_html, text_at, truncate};
use crate::client::{ClientError, EngineClient};
use crate::engine::{Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult};

const SNIPPET_LIMIT: usize = 200;

pub struct StackOverflowEngine {
    client: EngineClient,
    timeout: Duration,
}

impl StackOverflowEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

impl std::fmt::Debug for StackOverflowEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StackOverflowEngine")
    }
}

impl Engine for StackOverflowEngine {
    fn name(&self) -> &'static str {
        "stackoverflow"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let mut url = format!(
                "https://api.stackexchange.com/2.3/search/advanced?order=desc&sort=relevance&q={}&site=stackoverflow&pagesize={}",
                encode(&query.query),
                query.max_results
            );
            for (param, date) in [("fromdate", &query.from_date), ("todate", &query.to_date)] {
                if let Some(epoch) = date.as_deref().and_then(super::json::iso_to_epoch_seconds) {
                    url.push_str(&format!("&{param}={epoch}"));
                }
            }

            let response = match self
                .client
                .get(&url, &[("Accept", "application/json")])
                .await
            {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "stackoverflow did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("stackoverflow: {message}")));
                }
            };
            if response.status == 429 {
                return Err(EngineFailure::RateLimit {
                    detail: "stackexchange quota exhausted".to_string(),
                    retry_after_ms: None,
                });
            }
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "stackoverflow returned HTTP {}",
                    response.status
                )));
            }
            let payload: Value = serde_json::from_str(&response.body)
                .map_err(|e| EngineFailure::Error(format!("stackoverflow payload: {e}")))?;
            Ok(parse_items(&payload, query.max_results))
        })
    }
}

pub fn parse_items(payload: &Value, max: usize) -> Vec<RawResult> {
    let items = payload
        .get("items")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut out = Vec::new();
    for item in items.iter().take(max) {
        let title = as_str(item.get("title").unwrap_or(&Value::Null));
        let link = as_str(item.get("link").unwrap_or(&Value::Null));
        let (Some(title), Some(link)) = (title, link) else {
            continue;
        };
        let snippet = strip_html(as_str(item.get("body").unwrap_or(&Value::Null)).unwrap_or(""));
        let published_date = as_u64(item.get("creation_date").unwrap_or(&Value::Null))
            .and_then(|s| epoch_seconds_to_iso(s as i64));
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url: link.to_string(),
            snippet: truncate(&snippet, SNIPPET_LIMIT),
            published_date,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

pub struct GithubCodeEngine {
    client: EngineClient,
    timeout: Duration,
}

impl GithubCodeEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

impl std::fmt::Debug for GithubCodeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GithubCodeEngine")
    }
}

impl Engine for GithubCodeEngine {
    fn name(&self) -> &'static str {
        "github-code"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = format!(
                "https://api.github.com/search/code?q={}&per_page={}",
                encode(&query.query),
                query.max_results
            );
            let response = match self
                .client
                .get(
                    &url,
                    &[
                        ("Accept", "application/vnd.github+json"),
                        ("X-GitHub-Api-Version", "2022-11-28"),
                    ],
                )
                .await
            {
                Ok(r) => r,
                Err(ClientError::Timeout) => {
                    return Err(EngineFailure::Timeout(format!(
                        "github-code did not answer within {}ms",
                        self.timeout.as_millis()
                    )));
                }
                Err(ClientError::Transport(message)) => {
                    return Err(EngineFailure::Error(format!("github-code: {message}")));
                }
            };
            // Code search without a token is rate-limited to the point of uselessness,
            // and GitHub says so with 401/403 rather than an empty set. Reporting it as a
            // rate limit is the honest answer: the caller can add a token.
            if response.status == 403 || response.status == 401 {
                return Err(EngineFailure::RateLimit {
                    detail: "GitHub code search needs a token (FERRET_GITHUB_TOKEN)".to_string(),
                    retry_after_ms: None,
                });
            }
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "github-code returned HTTP {}",
                    response.status
                )));
            }
            let payload: Value = serde_json::from_str(&response.body)
                .map_err(|e| EngineFailure::Error(format!("github-code payload: {e}")))?;
            Ok(parse_code_items(&payload, query.max_results))
        })
    }
}

pub fn parse_code_items(payload: &Value, max: usize) -> Vec<RawResult> {
    let items = payload
        .get("items")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut out = Vec::new();
    for item in items.iter().take(max) {
        let repo = text_at(item, &["repository", "full_name"]);
        let path = as_str(item.get("path").unwrap_or(&Value::Null));
        let html_url = as_str(item.get("html_url").unwrap_or(&Value::Null));
        let (Some(repo), Some(path), Some(html_url)) = (repo, path, html_url) else {
            continue;
        };
        let description = text_at(item, &["repository", "description"]);
        // Both the description and the path, because ranking reads the snippet and one
        // of them alone loses about half the queryable text.
        let snippet = match description {
            Some(d) => format!("{d} — {path}"),
            None => path.to_string(),
        };
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: format!("{repo} — {path}"),
            url: html_url.to_string(),
            snippet,
            published_date: None,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

/// DevDocs, answered from a local catalogue.
///
/// The reference does the same thing: DevDocs' public site has no search API, so the
/// engine matches the query's tokens against a hand-written list of documentation slugs
/// that exist. It is the only engine in any pool that never leaves the process, which is
/// why it is also the only one that cannot fail.
pub struct DevDocsEngine;

/// The catalogue, copied from the reference. `slug` is DevDocs' own path segment;
/// `aliases` are the tokens a query would use to mean it.
const CATALOGUE: &[(&str, &[&str], &str, &str)] = &[
    (
        "react",
        &["react", "reactjs"],
        "React",
        "JavaScript library",
    ),
    ("vue", &["vue", "vuejs"], "Vue.js", "JavaScript framework"),
    ("angular", &["angular"], "Angular", "JavaScript framework"),
    ("svelte", &["svelte"], "Svelte", "JavaScript framework"),
    (
        "typescript",
        &["typescript", "ts"],
        "TypeScript",
        "Language",
    ),
    (
        "javascript",
        &["javascript", "js"],
        "JavaScript",
        "Language",
    ),
    ("node", &["node", "nodejs"], "Node.js", "Runtime"),
    ("python~3.12", &["python", "py"], "Python 3.12", "Language"),
    ("go", &["go", "golang"], "Go", "Language"),
    ("rust", &["rust"], "Rust", "Language"),
    ("css", &["css"], "CSS", "Web standard"),
    ("html", &["html"], "HTML", "Web standard"),
    ("http", &["http"], "HTTP", "Protocol"),
    (
        "postgresql",
        &["postgresql", "postgres"],
        "PostgreSQL",
        "Database",
    ),
    ("sqlite", &["sqlite"], "SQLite", "Database"),
    ("mysql", &["mysql"], "MySQL", "Database"),
    ("redis", &["redis"], "Redis", "Database"),
    ("docker", &["docker"], "Docker", "Tool"),
    ("git", &["git"], "Git", "Tool"),
    ("bash", &["bash", "shell"], "Bash", "Shell"),
    ("nginx", &["nginx"], "nginx", "Web server"),
    ("webpack~5", &["webpack"], "webpack 5", "Bundler"),
    (
        "tailwindcss",
        &["tailwind", "tailwindcss"],
        "Tailwind CSS",
        "CSS framework",
    ),
];

impl DevDocsEngine {
    pub fn new() -> Self {
        Self
    }
}

impl Default for DevDocsEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for DevDocsEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DevDocsEngine")
    }
}

impl Engine for DevDocsEngine {
    fn name(&self) -> &'static str {
        "devdocs"
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move { Ok(lookup(&query.query, query.max_results)) })
    }
}

pub fn lookup(query: &str, max: usize) -> Vec<RawResult> {
    let lowered = query.to_lowercase();
    let tokens: Vec<&str> = lowered
        .split([' ', '-', '_'])
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (slug, aliases, title, kind) in CATALOGUE {
        if !aliases.iter().any(|a| tokens.contains(a)) {
            continue;
        }
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: (*title).to_string(),
            // The slug may carry a version (`python~3.12`); the URL does not.
            url: format!(
                "https://devdocs.io/{}",
                slug.split('~').next().unwrap_or(slug)
            ),
            snippet: format!("{title} — {kind}"),
            published_date: None,
            rank: (out.len() + 1) as u32,
        });
        if out.len() >= max {
            break;
        }
    }
    out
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
    fn stackoverflow_items_map_to_results() {
        let payload: Value = serde_json::from_str(
            r#"{"items":[{"title":"How to read a file in Rust","link":"https://stackoverflow.com/q/1","body":"<p>Use <code>std::fs</code></p>","creation_date":1767225600}]}"#,
        )
        .unwrap();
        let results = parse_items(&payload, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "How to read a file in Rust");
        assert_eq!(
            results[0].snippet, "Use std::fs",
            "HTML is stripped from the body"
        );
        assert_eq!(
            results[0].published_date.as_deref(),
            Some("2026-01-01T00:00:00.000Z")
        );
    }

    #[test]
    fn a_stackoverflow_item_without_a_link_is_skipped() {
        let payload: Value =
            serde_json::from_str(r#"{"items":[{"title":"orphan","body":"x"}]}"#).unwrap();
        assert!(parse_items(&payload, 10).is_empty());
    }

    #[test]
    fn the_quota_flag_payload_is_still_a_payload() {
        // A rate-limited Stack Exchange response has no items and says why in-band.
        let payload: Value =
            serde_json::from_str(r#"{"error_id":502,"error_message":"throttled"}"#).unwrap();
        assert!(parse_items(&payload, 10).is_empty());
    }

    #[test]
    fn github_items_carry_repo_and_path_in_the_title() {
        let payload: Value = serde_json::from_str(
            r#"{"items":[{"path":"src/runtime.rs","html_url":"https://github.com/t/t/blob/main/src/runtime.rs",
                 "repository":{"full_name":"tokio-rs/tokio","description":"A runtime for Rust"}}]}"#,
        )
        .unwrap();
        let results = parse_code_items(&payload, 10);
        assert_eq!(results[0].title, "tokio-rs/tokio — src/runtime.rs");
        assert_eq!(results[0].snippet, "A runtime for Rust — src/runtime.rs");
    }

    #[test]
    fn a_github_item_without_a_description_uses_the_path() {
        let payload: Value = serde_json::from_str(
            r#"{"items":[{"path":"a.rs","html_url":"https://github.com/x/y/blob/main/a.rs","repository":{"full_name":"x/y"}}]}"#,
        )
        .unwrap();
        assert_eq!(parse_code_items(&payload, 10)[0].snippet, "a.rs");
    }

    #[test]
    fn devdocs_answers_from_its_catalogue_without_a_request() {
        let results = lookup("rust tutorial", 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].url, "https://devdocs.io/rust");
        assert_eq!(results[0].snippet, "Rust — Language");
    }

    #[test]
    fn a_versioned_slug_still_produces_a_plain_url() {
        let results = lookup("python", 10);
        assert_eq!(results[0].url, "https://devdocs.io/python");
        assert_eq!(results[0].title, "Python 3.12");
    }

    #[test]
    fn devdocs_matches_aliases_and_respects_the_limit() {
        assert_eq!(lookup("postgres and postgresql and redis", 1).len(), 1);
        assert!(
            lookup("kubernetes", 10).is_empty(),
            "not in the catalogue, so nothing"
        );
    }
}
