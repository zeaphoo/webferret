//! The MCP surface: two tools, schemas derived from Rust types, failures as stage
//! envelopes.
//!
//! Deliberately thin. It converts a request into a service call and a result into
//! content blocks; every decision about *what* the answer is already happened
//! below. The one thing it owns is the projection difference the reference spreads
//! across two files (`warning` -> `notice`), which lives in `ferret_core::surface`.

use std::sync::Arc;

use ferret_core::Vertical;
use ferret_core::surface::{failure_for_mcp, search_for_mcp, search_for_stream};
use ferret_fetch::{FetchRequest, Fetcher};
use ferret_search::{SearchRequest, SearchService, fanout};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::io::stdio;
use rmcp::{ErrorData, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Instructions handed to a client on initialise. Kept short: the tool
/// descriptions carry the detail, and a client that ignores instructions still
/// gets a usable server.
const INSTRUCTIONS: &str = "\
webferret is a local-first web intelligence server.

- `search` fans out across public engines and returns ranked results with a
  per-result score decomposition. It never fetches page bodies.
- `fetch` retrieves one page and returns markdown, metadata and links. It reports
  which tier served the bytes.

Failures carry a machine-readable `error` code and a `stage`. A `browser_unavailable`
failure means this host has no browser engine — the page is not broken. Every result
is cached locally under $FERRET_DATA_DIR; nothing is sent to a third party.";

/// `query` is `string | string[]` in the reference's schema, and on the wire it is
/// whichever the caller sent. An enum so the derived JSON Schema advertises both and the
/// array keeps its order.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum QueryInput {
    One(String),
    Many(Vec<String>),
}

fn one_or_many<'de, D>(deserializer: D) -> Result<QueryInput, D::Error>
where
    D: serde::Deserializer<'de>,
{
    QueryInput::deserialize(deserializer)
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SearchParams {
    /// One query, or a list of phrasings to hedge at once.
    ///
    /// An array is dispatched as every engine × every query, fused by reciprocal rank;
    /// it costs one call and no extra wall time, because the dispatches are concurrent.
    #[serde(deserialize_with = "one_or_many")]
    #[schemars(with = "QueryInput")]
    pub query: QueryInput,
    /// Maximum results to return. Defaults to 10.
    #[serde(default)]
    pub max_results: Option<usize>,
    /// Restrict the engine pool to these engine names.
    #[serde(default)]
    pub engines: Option<Vec<String>>,
    /// Vertical hint. Overrides the classifier.
    #[serde(default)]
    pub category: Option<Vertical>,
    /// BCP-47 language hint.
    #[serde(default)]
    pub language: Option<String>,
    /// ISO 3166-1 alpha-2 country hint.
    #[serde(default)]
    pub country: Option<String>,
    /// Ask the engines again instead of serving a stored answer.
    #[serde(default)]
    pub force_refresh: Option<bool>,
    /// `fast` is the only implemented depth. Anything else runs the fast tier and
    /// reports that page reading is not available yet.
    #[serde(default)]
    pub search_depth: Option<String>,
    /// `evidence` (default) or `stream_answer`.
    #[serde(default)]
    pub format: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct FetchParams {
    /// Absolute URL to fetch.
    pub url: String,
    /// Force browser rendering, skipping the cheap tiers.
    #[serde(default)]
    pub render_js: Option<bool>,
    /// Truncate the markdown to this many characters.
    #[serde(default)]
    pub max_chars: Option<usize>,
    /// Read the page again instead of serving a stored capture, then replace it.
    #[serde(default)]
    pub force_refresh: Option<bool>,
}

/// The server. Holds only the two services; no tool logic lives here.
#[derive(Clone)]
pub struct WebferretServer {
    search: Arc<SearchService>,
    fetcher: Arc<Fetcher>,
}

impl WebferretServer {
    pub fn new(search: Arc<SearchService>, fetcher: Arc<Fetcher>) -> Self {
        Self { search, fetcher }
    }

    /// Serve over stdio until the client disconnects.
    ///
    /// Logging is the caller's responsibility and must go to stderr: stdout is the
    /// protocol channel, and one stray line makes the client fail to parse the
    /// session.
    pub async fn serve_stdio(self) -> anyhow::Result<()> {
        let service = self.serve(stdio()).await?;
        service.waiting().await?;
        Ok(())
    }
}

#[tool_router]
impl WebferretServer {
    #[tool(
        description = "Multi-engine web search with weighted rank fusion and a per-result \
                       score decomposition. Never fetches page bodies."
    )]
    async fn search(
        &self,
        Parameters(params): Parameters<SearchParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let queries = match params.query {
            QueryInput::One(q) => vec![q],
            QueryInput::Many(qs) => crate::fanout::normalize_queries(&qs),
        };
        if queries.is_empty() {
            return Err(ErrorData::invalid_params(
                "query must contain at least one non-empty string",
                None,
            ));
        }
        let mut request = SearchRequest::over(queries.clone());
        if let Some(n) = params.max_results {
            request.max_results = n.clamp(1, 50);
        }
        request.engines = params.engines;
        request.vertical = params.category;
        request.language = params.language;
        request.country = params.country;
        request.force_refresh = params.force_refresh.unwrap_or(false);

        let mut output = self.search.search(request).await;

        // Depth is accepted but only the fast tier exists. Saying so is the whole
        // point: a caller must not believe it received page text.
        let requested_depth = params.search_depth.as_deref().unwrap_or("fast");
        if requested_depth != "fast" && requested_depth != "ultra-fast" {
            let note = format!(
                "search_depth={requested_depth} is not implemented yet; this response is \
                 the fast tier (engines only, no page text). Page reading and reranking \
                 arrive with the fetch-extract layer."
            );
            output.warning = Some(match output.warning {
                Some(existing) => format!("{existing} {note}"),
                None => note,
            });
        }

        let payload = if params.format.as_deref() == Some("stream_answer") {
            search_for_stream(&output)
        } else {
            search_for_mcp(&output)
        };

        // `failed` is the only search status that is a tool error; `partial` and
        // `empty` are successes and must not be flagged.
        let blocks = vec![ContentBlock::text(
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into()),
        )];
        Ok(if output.status == ferret_core::SearchStatus::Failed {
            CallToolResult::error(blocks)
        } else {
            CallToolResult::success(blocks)
        })
    }

    #[tool(
        description = "Fetch one URL and return clean markdown, metadata and links. \
                       Reports which tier served the bytes; a `browser_unavailable` \
                       failure means this host cannot render, not that the page is broken."
    )]
    async fn fetch(
        &self,
        Parameters(params): Parameters<FetchParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let request = FetchRequest {
            render: params.render_js.unwrap_or(false),
            force_refresh: params.force_refresh.unwrap_or(false),
            headers: Vec::new(),
        };
        let outcome = self.fetcher.fetch(&params.url, &request).await;

        if let Some(failure) = &outcome.failure {
            // Over MCP a failure is a stage envelope, not the payload. The payload
            // is discarded here on purpose.
            let envelope = failure_for_mcp(failure);
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                serde_json::to_string_pretty(&envelope).unwrap_or_else(|_| "{}".into()),
            )]));
        }

        let mut payload = serde_json::to_value(&outcome.payload)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        if let Some(max) = params.max_chars
            && let Some(md) = payload.get_mut("markdown").and_then(|v| v.as_str())
        {
            let clipped: String = md.chars().take(max).collect();
            payload["markdown"] = serde_json::Value::String(clipped);
        }

        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into()),
        )]))
    }
}

#[tool_handler]
impl ServerHandler for WebferretServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("webferret", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

/// The tool catalogue, for tests and for `ferret tools`.
#[derive(Debug, Clone, Serialize)]
pub struct ToolSummary {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: serde_json::Value,
}

pub fn tool_catalogue() -> Vec<ToolSummary> {
    vec![
        ToolSummary {
            name: "search",
            description: "Multi-engine web search with weighted rank fusion and a per-result \
                          score decomposition. Never fetches page bodies.",
            input_schema: serde_json::to_value(schemars::schema_for!(SearchParams))
                .unwrap_or(serde_json::Value::Null),
        },
        ToolSummary {
            name: "fetch",
            description: "Fetch one URL and return clean markdown, metadata and links.",
            input_schema: serde_json::to_value(schemars::schema_for!(FetchParams))
                .unwrap_or(serde_json::Value::Null),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The schema is derived, not hand-written — which is only worth anything if the
    /// derivation actually produces required properties.
    #[test]
    fn every_tool_has_a_derived_schema_with_its_required_fields() {
        let catalogue = tool_catalogue();
        assert_eq!(catalogue.len(), 2);
        for tool in &catalogue {
            assert!(!tool.name.is_empty());
            assert!(!tool.description.is_empty());
            let schema = &tool.input_schema;
            assert!(
                schema
                    .get("properties")
                    .and_then(|p| p.as_object())
                    .is_some_and(|p| !p.is_empty()),
                "{} produced no properties: {schema}",
                tool.name
            );
        }

        let search = catalogue.iter().find(|t| t.name == "search").unwrap();
        let required = search
            .input_schema
            .get("required")
            .and_then(|r| r.as_array())
            .expect("search should require `query`");
        assert!(required.iter().any(|v| v == "query"));

        let fetch = catalogue.iter().find(|t| t.name == "fetch").unwrap();
        let required = fetch
            .input_schema
            .get("required")
            .and_then(|r| r.as_array())
            .expect("fetch should require `url`");
        assert!(required.iter().any(|v| v == "url"));
    }

    #[test]
    fn the_search_schema_names_the_vertical_enum() {
        let catalogue = tool_catalogue();
        let search = catalogue.iter().find(|t| t.name == "search").unwrap();
        let text = search.input_schema.to_string();
        assert!(
            text.contains("general"),
            "vertical enum should be in the schema: {text}"
        );
        assert!(text.contains("papers"));
    }
}
