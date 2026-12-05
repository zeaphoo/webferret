//! `ferret verify`: the end-to-end smoke check, one capability per line.
//!
//! Transcribed from the reference's `cli/verify.ts` and `cli/tui/actions/verify-e2e.ts`. The contract
//! is in the exit code: `0` when nothing hard-failed, `1` otherwise, and **`skipped` counts as
//! passing** — a capability this build does not have is not a broken install.
//!
//! # The five capabilities, and which of them can pass here
//!
//! | capability | reference | here |
//! |---|---|---|
//! | `search` | a live query through the provider | same: engines, pool, fusion |
//! | `fetch` | one page, counted in chars | same |
//! | `extract` | metadata mode | same |
//! | `synthesis` | an LLM round trip | **skipped**: no LLM exists to round trip to |
//! | `mcp-wiring` | an entry in each client's config | same probe, against `webferret` |
//!
//! `synthesis` is the interesting one. The reference's probe fails on a machine without a provider
//! key and passes on one with it, because synthesis is a capability it has. This build has no
//! synthesis at all — `research` returns a brief and `agent` returns a listing, both saying
//! `sampling_supported: false` — so the honest result is `skipped` with the reason, not `fail`. A
//! `fail` would tell an operator to fix something that does not exist.

use std::path::Path;

use ferret_config::Config;
use ferret_fetch::{FetchRequest, Fetcher};
use ferret_search::{SearchRequest, SearchService};

use crate::agents::{ConnectedAgent, home_dir, read_connected_agents};

/// One capability's verdict.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Capability {
    pub capability: String,
    pub status: &'static str,
    pub detail: String,
}

impl Capability {
    fn pass(capability: &str, detail: impl Into<String>) -> Self {
        Self {
            capability: capability.to_string(),
            status: "pass",
            detail: detail.into(),
        }
    }
    fn fail(capability: &str, detail: impl Into<String>) -> Self {
        Self {
            capability: capability.to_string(),
            status: "fail",
            detail: detail.into(),
        }
    }
    fn skipped(capability: &str, detail: impl Into<String>) -> Self {
        Self {
            capability: capability.to_string(),
            status: "skipped",
            detail: detail.into(),
        }
    }
}

/// One client's wiring verdict, in the reference's shape.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WiringResult {
    pub agent_id: String,
    pub agent_name: String,
    pub config_path: Option<String>,
    pub status: &'static str,
    pub detail: String,
}

/// What `ferret verify` reports.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyReport {
    pub status: &'static str,
    pub capabilities: Vec<Capability>,
    pub mcp_wiring_results: Vec<WiringResult>,
    pub all_passed: bool,
    /// Counts `fail` only: a skipped capability never increments it.
    pub hard_failure_count: usize,
}

/// The default probe set, over a real search service and fetcher.
///
/// Takes the two services so a caller can pass exactly what it built — the CLI passes
/// `build_search(&config)` and `Fetcher::from_config(&config)`, the same pair every tool uses, so a
/// verification that passes is a verification of the wiring the tools get.
pub async fn verify(
    _config: &Config,
    search: &SearchService,
    fetcher: &Fetcher,
    home: &Path,
) -> VerifyReport {
    let mut capabilities = Vec::new();

    // search: one query, and the count is the verdict.
    let query = "reciprocal rank fusion";
    let output = search.search(SearchRequest::new(query)).await;
    if output.results.is_empty() {
        capabilities.push(Capability::fail(
            "search",
            format!(
                "search returned 0 results (status `{}`, reason `{}`) — check connectivity, or \
                 narrow the engines with FERRET_ENGINES",
                serde_json::to_value(output.status)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| "unknown".to_string()),
                output
                    .reason
                    .as_ref()
                    .and_then(|r| serde_json::to_value(r).ok())
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| "none".to_string())
            ),
        ));
    } else {
        capabilities.push(Capability::pass(
            "search",
            format!("{} results for \"{query}\"", output.results.len()),
        ));
    }

    // fetch: one page, reported in characters. example.com because it is the page whose contract
    // (resolves, returns one paragraph, no challenge) is the least likely to change.
    let fetched = fetcher
        .fetch("https://example.com/", &FetchRequest::default())
        .await;
    match &fetched.failure {
        None if !fetched.payload.markdown.is_empty() => capabilities.push(Capability::pass(
            "fetch",
            format!("fetched {} chars", fetched.payload.markdown.chars().count()),
        )),
        _ => capabilities.push(Capability::fail(
            "fetch",
            format!(
                "fetch failed: {}",
                fetched
                    .failure
                    .as_ref()
                    .map(|f| f.reason.clone())
                    .or_else(|| fetched.payload.error.clone())
                    .unwrap_or_else(|| "empty body".to_string())
            ),
        )),
    }

    // extract: metadata mode over the same HTML, so extraction is tested without a second fetch.
    match &fetched.raw_html {
        None => capabilities.push(Capability::skipped(
            "extract",
            "no raw HTML from the fetch probe — extraction reads the markup, not the markdown",
        )),
        Some(html) => {
            let request =
                ferret_fetch::extract_tool::ExtractRequest::metadata("https://example.com/");
            let (extracted, notice) = ferret_fetch::extract_tool::run(&request, html);
            match extracted {
                ferret_fetch::extract_tool::Extracted::Metadata(metadata) => {
                    capabilities.push(Capability::pass(
                        "extract",
                        format!("extracted title={:?}", metadata.title.unwrap_or_default()),
                    ));
                }
                other => capabilities.push(Capability::fail(
                    "extract",
                    format!(
                        "extraction returned {}: {}",
                        match other {
                            ferret_fetch::extract_tool::Extracted::Selector(_) =>
                                "a selector result",
                            ferret_fetch::extract_tool::Extracted::Tables(_) => "tables",
                            ferret_fetch::extract_tool::Extracted::Nothing(_) => "nothing",
                            ferret_fetch::extract_tool::Extracted::Metadata(_) => "metadata",
                        },
                        notice.unwrap_or_else(|| "no notice".to_string())
                    ),
                )),
            }
        }
    }

    // synthesis: not a capability of this build. Named.
    capabilities.push(Capability::skipped(
        "synthesis",
        "no LLM in this build — `research` returns a cited brief and `agent` returns a listing, \
         both with `sampling_supported: false`. Nothing to probe, so nothing to fix",
    ));

    // mcp-wiring: the same client probe `status` uses.
    let wiring = wiring_results(&read_connected_agents(home));
    capabilities.push(wiring_capability(&wiring));

    let hard_failure_count = capabilities.iter().filter(|c| c.status == "fail").count();
    VerifyReport {
        status: if hard_failure_count == 0 {
            "ok"
        } else {
            "failed"
        },
        capabilities,
        mcp_wiring_results: wiring,
        all_passed: hard_failure_count == 0,
        hard_failure_count,
    }
}

fn wiring_results(agents: &[ConnectedAgent]) -> Vec<WiringResult> {
    agents
        .iter()
        .map(|agent| {
            let (status, detail) = if agent.configured {
                (
                    "pass",
                    format!("{} has a webferret entry", agent.display_name),
                )
            } else if agent.path.starts_with("(use") {
                // Nothing readable to check, and the reference says so rather than guessing.
                (
                    "skipped",
                    "Claude Code keeps its MCP servers in its own state — run `claude mcp list`"
                        .to_string(),
                )
            } else {
                (
                    "fail",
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
                config_path: if agent.path.starts_with("(use") {
                    None
                } else {
                    Some(agent.path.clone())
                },
                status,
                detail,
            }
        })
        .collect()
}

/// The `mcp-wiring` capability rolls the per-client results into one line, in the reference's
/// wording: no clients wired at all is `skipped`, any `fail` is `fail`.
fn wiring_capability(results: &[WiringResult]) -> Capability {
    if results.is_empty() {
        return Capability::skipped(
            "mcp-wiring",
            "no MCP clients found — point one at `ferret mcp` by hand; `init` is not implemented",
        );
    }
    let failed: Vec<&WiringResult> = results.iter().filter(|r| r.status == "fail").collect();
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
                .map(|r| format!("{} ({})", r.agent_name, r.detail))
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

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ferret-ops-verify-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wiring(configured: bool) -> Vec<WiringResult> {
        vec![WiringResult {
            agent_id: "cursor".to_string(),
            agent_name: "Cursor".to_string(),
            config_path: Some("/home/x/.cursor/mcp.json".to_string()),
            status: if configured { "pass" } else { "fail" },
            detail: "detail".to_string(),
        }]
    }

    #[test]
    fn a_skipped_capability_is_not_a_hard_failure() {
        let capabilities = [
            Capability::pass("search", "1 result"),
            Capability::skipped("synthesis", "no LLM"),
        ];
        let hard = capabilities.iter().filter(|c| c.status == "fail").count();
        assert_eq!(hard, 0, "skipped never counts");
    }

    #[test]
    fn wiring_rolls_up_to_one_line() {
        assert_eq!(wiring_capability(&wiring(true)).status, "pass");
        let failed = wiring_capability(&wiring(false));
        assert_eq!(failed.status, "fail");
        assert!(
            failed.detail.contains("not implemented"),
            "{}",
            failed.detail
        );
    }

    #[test]
    fn no_clients_at_all_is_skipped_rather_than_failed() {
        assert_eq!(wiring_capability(&[]).status, "skipped");
    }

    #[test]
    fn a_cli_client_with_nothing_to_read_is_skipped() {
        let results = wiring_results(&[ConnectedAgent {
            id: "claude-code".to_string(),
            display_name: "Claude Code".to_string(),
            configured: false,
            path: "(use `claude mcp list`)".to_string(),
        }]);
        assert_eq!(results[0].status, "skipped");
        assert_eq!(results[0].config_path, None);
    }

    #[test]
    fn the_report_status_follows_hard_failure_count_only() {
        let dir = temp("status");
        let capabilities = [
            Capability::pass("search", "1"),
            Capability::skipped("synthesis", "no LLM"),
        ];
        let hard = capabilities.iter().filter(|c| c.status == "fail").count();
        let report = VerifyReport {
            status: if hard == 0 { "ok" } else { "failed" },
            capabilities: capabilities.to_vec(),
            mcp_wiring_results: Vec::new(),
            all_passed: hard == 0,
            hard_failure_count: hard,
        };
        assert!(report.all_passed);
        assert_eq!(report.status, "ok");
        assert!(dir.exists());
    }
}
