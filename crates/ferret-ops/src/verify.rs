//! `ferret verify`: the end-to-end smoke check, one capability per line.
//!
//! The contract is the exit code: `0` when nothing hard-failed, `1` otherwise, and **`skipped` counts
//! as passing** — a capability this build does not have is not a broken install. `spec/verify.md` is
//! the written form.
//!
//! # The five capabilities, and which of them can pass here
//!
//! | capability | this build |
//! |---|---|
//! | `search` | a live query: engines, pool, fusion |
//! | `fetch` | one page, counted in characters |
//! | `extract` | metadata mode over the HTML the fetch already retrieved |
//! | `synthesis` | **skipped**: no tool here calls a model |
//! | `mcp-wiring` | one line per detected MCP client, rolled up |
//!
//! `synthesis` is the interesting one. A probe that fails on a machine without a provider key tells
//! an operator to go and find a key for a feature that does not exist. The honest result is
//! `skipped` with the reason.

use std::path::Path;

use ferret_core::{SearchStatus, SearchStatusReason};
use ferret_fetch::{FetchRequest, Fetcher};
use ferret_search::{SearchRequest, SearchService};
use serde::Serialize;

use crate::agents::{ConnectedAgent, home_dir, read_connected_agents};

/// The live query the search probe asks. A phrase with an unambiguous answer, so a zero-result
/// failure means the engines were blocked rather than that the question was hard.
const PROBE_QUERY: &str = "reciprocal rank fusion";
/// The page the fetch probe reads: one paragraph, no challenge, no JavaScript.
const PROBE_URL: &str = "https://example.com/";

/// How a probe ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pass,
    Fail,
    Skipped,
}

impl Status {
    /// The wire name, taken from the same serialisation the response uses, so a hand-written table
    /// cannot disagree with what a caller reads.
    fn wire(self) -> String {
        wire_name(&self)
    }
}

impl std::fmt::Display for Status {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.pad(self.wire().as_str())
    }
}

/// A value's name as it appears on the wire.
fn wire_name<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|serialised| serialised.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string())
}

/// One capability's verdict.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Capability {
    pub capability: String,
    pub status: Status,
    pub detail: String,
}

impl Capability {
    fn new(capability: &str, status: Status, detail: impl Into<String>) -> Self {
        Self {
            capability: capability.to_string(),
            status,
            detail: detail.into(),
        }
    }

    fn pass(capability: &str, detail: impl Into<String>) -> Self {
        Self::new(capability, Status::Pass, detail)
    }

    fn fail(capability: &str, detail: impl Into<String>) -> Self {
        Self::new(capability, Status::Fail, detail)
    }

    fn skipped(capability: &str, detail: impl Into<String>) -> Self {
        Self::new(capability, Status::Skipped, detail)
    }
}

/// One client's wiring verdict.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WiringResult {
    pub agent_id: String,
    pub agent_name: String,
    pub config_path: Option<String>,
    pub status: Status,
    pub detail: String,
}

/// What `ferret verify` reports.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyReport {
    pub status: &'static str,
    pub capabilities: Vec<Capability>,
    pub mcp_wiring_results: Vec<WiringResult>,
    pub all_passed: bool,
    /// Counts `fail` only: a skipped capability never increments it.
    pub hard_failure_count: usize,
}

impl VerifyReport {
    fn of(capabilities: Vec<Capability>, mcp_wiring_results: Vec<WiringResult>) -> Self {
        let hard_failure_count = capabilities
            .iter()
            .filter(|capability| capability.status == Status::Fail)
            .count();
        Self {
            status: if hard_failure_count == 0 {
                "ok"
            } else {
                "failed"
            },
            capabilities,
            mcp_wiring_results,
            all_passed: hard_failure_count == 0,
            hard_failure_count,
        }
    }
}

/// The default probe set, over a real search service and fetcher.
///
/// Takes the two services so a caller can pass exactly what it built — the CLI passes the same pair
/// every tool uses, so a verification that passes is a verification of the wiring the tools get.
pub async fn verify(search: &SearchService, fetcher: &Fetcher, home: &Path) -> VerifyReport {
    let mut capabilities = Vec::new();

    let output = search.search(SearchRequest::new(PROBE_QUERY)).await;
    capabilities.push(search_capability(
        output.status,
        output.reason,
        output.results.len(),
    ));

    let fetched = fetcher.fetch(PROBE_URL, &FetchRequest::default()).await;
    capabilities.push(fetch_capability(
        &fetched.failure.map(|failure| failure.reason),
        Some(fetched.payload.markdown.as_str()),
        fetched.payload.error.as_deref(),
    ));
    capabilities.push(extract_capability(fetched.raw_html.as_deref()));

    // Not a capability of this build. Named, with the reason.
    capabilities.push(Capability::skipped(
        "synthesis",
        "no LLM in this build — no tool calls a model, so there is nothing to probe and nothing \
         to fix",
    ));

    let wiring = wiring_results(&read_connected_agents(home));
    capabilities.push(wiring_capability(&wiring));

    VerifyReport::of(capabilities, wiring)
}

/// One query, and the count is the verdict. A failure carries the response's own status and reason
/// codes, because "0 results" alone does not say whether the engines were blocked.
fn search_capability(
    status: SearchStatus,
    reason: Option<SearchStatusReason>,
    results: usize,
) -> Capability {
    if results > 0 {
        return Capability::pass("search", format!("{results} results for \"{PROBE_QUERY}\""));
    }
    let reason = reason
        .map(|reason| wire_name(&reason))
        .unwrap_or_else(|| "none".to_string());
    Capability::fail(
        "search",
        format!(
            "search returned 0 results (status `{}`, reason `{reason}`) — check connectivity, or \
             narrow the engines with FERRET_ENGINES",
            wire_name(&status)
        ),
    )
}

/// One page, reported in characters.
fn fetch_capability(
    failure_reason: &Option<String>,
    markdown: Option<&str>,
    error: Option<&str>,
) -> Capability {
    match (failure_reason, markdown) {
        (None, Some(markdown)) if !markdown.is_empty() => Capability::pass(
            "fetch",
            format!("fetched {} chars", markdown.chars().count()),
        ),
        (reason, _) => Capability::fail(
            "fetch",
            format!(
                "fetch failed: {}",
                reason
                    .clone()
                    .or_else(|| error.map(str::to_string))
                    .unwrap_or_else(|| "empty body".to_string())
            ),
        ),
    }
}

/// Metadata mode over HTML that was already fetched: extraction reads markup, so a second fetch would
/// test the network twice and extraction once.
fn extract_capability(raw_html: Option<&str>) -> Capability {
    use ferret_fetch::extract_tool::{ExtractRequest, Extracted, run};

    let Some(html) = raw_html else {
        return Capability::skipped(
            "extract",
            "no raw HTML from the fetch probe — extraction reads the markup, not the markdown",
        );
    };
    let request = ExtractRequest::metadata(PROBE_URL);
    match run(&request, html) {
        (Extracted::Metadata(metadata), _) => Capability::pass(
            "extract",
            format!("extracted title={:?}", metadata.title.unwrap_or_default()),
        ),
        (other, notice) => Capability::fail(
            "extract",
            format!(
                "extraction returned {}: {}",
                other.kind(),
                notice.unwrap_or_else(|| "no notice".to_string())
            ),
        ),
    }
}

fn wiring_results(agents: &[ConnectedAgent]) -> Vec<WiringResult> {
    agents
        .iter()
        .map(|agent| {
            // A configuration that lives in a client's own state has nothing to read.
            let unreadable = agent.path.starts_with("(use");
            let (status, detail) = if agent.configured {
                (
                    Status::Pass,
                    format!("{} has a webferret entry", agent.display_name),
                )
            } else if unreadable {
                (
                    Status::Skipped,
                    "Claude Code keeps its MCP servers in its own state — run `claude mcp list`"
                        .to_string(),
                )
            } else {
                (
                    Status::Fail,
                    format!(
                        "no webferret entry at {} — this build has no `init`, so add \
                         `{{\"command\": \"ferret\", \"args\": [\"mcp\"]}}` to that file by hand",
                        agent.path
                    ),
                )
            };
            WiringResult {
                agent_id: agent.id.clone(),
                agent_name: agent.display_name.clone(),
                config_path: (!unreadable).then(|| agent.path.clone()),
                status,
                detail,
            }
        })
        .collect()
}

/// The `mcp-wiring` capability rolls the per-client results into one line: no clients detected is
/// `skipped`, any `fail` is `fail`.
fn wiring_capability(results: &[WiringResult]) -> Capability {
    if results.is_empty() {
        return Capability::skipped(
            "mcp-wiring",
            "no MCP clients found — point one at `ferret mcp` by hand; `init` is not implemented",
        );
    }
    let failed: Vec<&WiringResult> = results
        .iter()
        .filter(|result| result.status == Status::Fail)
        .collect();
    if failed.is_empty() {
        return Capability::pass("mcp-wiring", "every detected client has a webferret entry");
    }
    Capability::fail(
        "mcp-wiring",
        format!(
            "MCP wiring missing for: {}. `init` is not implemented in this build; add \
             `{{\"command\": \"ferret\", \"args\": [\"mcp\"]}}` to each file by hand",
            failed
                .iter()
                .map(|result| format!("{} ({})", result.agent_name, result.detail))
                .collect::<Vec<_>>()
                .join("; ")
        ),
    )
}

/// The home directory the wiring probe reads. Exists so the default is one call site, not three.
pub fn default_home() -> std::path::PathBuf {
    home_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wiring(configured: bool) -> Vec<WiringResult> {
        vec![WiringResult {
            agent_id: "cursor".to_string(),
            agent_name: "Cursor".to_string(),
            config_path: Some("/home/x/.cursor/mcp.json".to_string()),
            status: if configured {
                Status::Pass
            } else {
                Status::Fail
            },
            detail: "detail".to_string(),
        }]
    }

    #[test]
    fn a_skipped_capability_is_not_a_hard_failure() {
        let report = VerifyReport::of(
            vec![
                Capability::pass("search", "1 result"),
                Capability::skipped("synthesis", "no LLM"),
            ],
            Vec::new(),
        );
        assert_eq!(report.hard_failure_count, 0);
        assert!(report.all_passed);
        assert_eq!(report.status, "ok");
    }

    #[test]
    fn one_failure_makes_the_report_failed() {
        let report = VerifyReport::of(
            vec![
                Capability::pass("search", "1 result"),
                Capability::fail("fetch", "nothing"),
                Capability::skipped("synthesis", "no LLM"),
            ],
            Vec::new(),
        );
        assert_eq!(report.hard_failure_count, 1);
        assert!(!report.all_passed);
        assert_eq!(report.status, "failed");
    }

    #[test]
    fn the_status_names_are_the_wire_names() {
        assert_eq!(Status::Pass.wire(), "pass");
        assert_eq!(Status::Fail.wire(), "fail");
        assert_eq!(Status::Skipped.wire(), "skipped");
    }

    #[test]
    fn a_zero_result_search_names_its_reason_code() {
        let capability = search_capability(
            SearchStatus::Failed,
            Some(SearchStatusReason::AllEnginesFailed),
            0,
        );
        assert_eq!(capability.status, Status::Fail);
        assert!(
            capability.detail.contains("`failed`"),
            "{}",
            capability.detail
        );
        assert!(
            capability.detail.contains("`all_engines_failed`"),
            "{}",
            capability.detail
        );
    }

    #[test]
    fn a_result_count_is_the_pass_verdict() {
        let capability = search_capability(SearchStatus::Ok, None, 7);
        assert_eq!(capability.status, Status::Pass);
        assert!(
            capability.detail.contains("7 results"),
            "{}",
            capability.detail
        );
    }

    #[test]
    fn wiring_rolls_up_to_one_line() {
        assert_eq!(wiring_capability(&wiring(true)).status, Status::Pass);
        let failed = wiring_capability(&wiring(false));
        assert_eq!(failed.status, Status::Fail);
        assert!(
            failed.detail.contains("not implemented"),
            "{}",
            failed.detail
        );
    }

    #[test]
    fn no_clients_at_all_is_skipped_rather_than_failed() {
        assert_eq!(wiring_capability(&[]).status, Status::Skipped);
    }

    #[test]
    fn a_cli_client_with_nothing_to_read_is_skipped() {
        let results = wiring_results(&[ConnectedAgent {
            id: "claude-code".to_string(),
            display_name: "Claude Code".to_string(),
            configured: false,
            path: "(use `claude mcp list`)".to_string(),
        }]);
        assert_eq!(results[0].status, Status::Skipped);
        assert_eq!(results[0].config_path, None);
    }

    #[test]
    fn an_empty_body_is_a_fetch_failure() {
        assert_eq!(fetch_capability(&None, Some(""), None).status, Status::Fail);
        assert_eq!(
            fetch_capability(&None, Some("chars"), None).status,
            Status::Pass
        );
        assert_eq!(fetch_capability(&None, None, None).status, Status::Fail);
        // A failure reason wins over the payload's error string.
        let capability = fetch_capability(
            &Some("ssrf_private_target".to_string()),
            None,
            Some("other"),
        );
        assert!(capability.detail.contains("ssrf_private_target"));
    }

    #[test]
    fn extraction_without_html_is_skipped_not_failed() {
        let capability = extract_capability(None);
        assert_eq!(capability.status, Status::Skipped);
        assert!(capability.detail.contains("no raw HTML"));
    }
}
