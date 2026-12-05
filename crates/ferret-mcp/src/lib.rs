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
- `extract` reads one page in a named shape: `metadata`, a CSS `selector`, or `tables`.
- `crawl` walks one origin breadth- or depth-first, robots-aware, and returns each
  page extracted.
- `diff` compares two captures or two texts as a unified diff, hunks or a summary.
  It is a pure function of its inputs and needs no network.
- `find-similar` fuses a local full-text pass with a web search by reciprocal rank.
  There is no embedding index in this build, and the response says so.
- `cache` searches, counts, clears and change-checks the local store. A change check
  re-fetches each matching page and reports what moved.
- `watch` registers a URL with an interval and reports what changed. There is no daemon:
  a check runs when you ask, or when another tool call notices the job is overdue.
- `research` decomposes a question, fans out, gates the sources and returns a cited brief.
  No language model is involved: the brief is structured evidence, and the response says
  `sampling_supported: false`.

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
    config: ferret_config::Config,
}

impl WebferretServer {
    pub fn new(search: Arc<SearchService>, fetcher: Arc<Fetcher>) -> Self {
        Self::with_config(search, fetcher, ferret_config::Config::default())
    }

    /// The server, with the configuration the surfaces were built from.
    pub fn with_config(
        search: Arc<SearchService>,
        fetcher: Arc<Fetcher>,
        config: ferret_config::Config,
    ) -> Self {
        Self {
            search,
            fetcher,
            config,
        }
    }

    /// Serve over stdio until the client disconnects.
    ///
    /// Logging is the caller's responsibility and must go to stderr: stdout is the
    /// protocol channel, and one stray line makes the client fail to parse the
    /// session.
    /// Give overdue watch jobs a chance to run, without making the caller wait.
    ///
    /// The reference's lazy-execution model: no daemon, and every *other* tool call is the
    /// scheduler. Spawned rather than awaited so a job that takes twenty seconds cannot inflate
    /// an unrelated `search` by twenty seconds; the sweep guards its own re-entrancy.
    fn sweep_watch(&self) {
        let fetcher = Arc::clone(&self.fetcher);
        tokio::spawn(async move {
            ferret_fetch::watch::trigger_overdue(&fetcher).await;
        });
    }

    pub async fn serve_stdio(self) -> anyhow::Result<()> {
        let service = self.serve(stdio()).await?;
        service.waiting().await?;
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ExtractParams {
    /// Absolute URL to read. The page is fetched (and cached) before extraction.
    pub url: String,
    /// Which extraction to run. `metadata`, `selector` and `tables` are implemented;
    /// `schema`, `structured` and `brand` answer with a notice naming themselves.
    #[serde(default)]
    pub mode: Option<ferret_core::ExtractMode>,
    /// CSS selector, required by `mode: selector`.
    #[serde(default)]
    pub css_selector: Option<String>,
    /// Return every match of the selector instead of the first.
    #[serde(default)]
    pub multiple: Option<bool>,
    /// Read the page again instead of using a stored capture.
    #[serde(default)]
    pub force_refresh: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CrawlParams {
    /// Seed URL. Only pages on the same origin are followed.
    pub url: String,
    /// How many link levels below the seed to follow. Default 2.
    #[serde(default)]
    pub max_depth: Option<usize>,
    /// Upper bound on pages read. Default 20.
    #[serde(default)]
    pub max_pages: Option<usize>,
    /// `bfs` or `dfs`. `sitemap`, `map` and `auto` are not implemented and say so.
    #[serde(default)]
    pub strategy: Option<String>,
    /// Regular expressions a URL must match to be followed.
    #[serde(default)]
    pub include_patterns: Option<Vec<String>>,
    /// Regular expressions a URL must not match to be followed.
    #[serde(default)]
    pub exclude_patterns: Option<Vec<String>>,
    /// Report every discovered edge as `from`/`to`.
    #[serde(default)]
    pub extract_links: Option<bool>,
    /// Read pages again instead of using stored captures.
    #[serde(default)]
    pub force_refresh: Option<bool>,
}

/// One side of a comparison: the text itself, or a URL to read from the cache.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DiffSide {
    /// The text. Wins over `url` when both are given.
    #[serde(default)]
    pub markdown: Option<String>,
    /// A URL whose cached capture is the side. Requires a prior `fetch`.
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DiffParams {
    pub old: Option<DiffSide>,
    pub new: Option<DiffSide>,
    /// `unified` (default), `hunks` or `summary`.
    #[serde(default)]
    pub output: Option<String>,
    /// `line` (default) or `word`. `section` is not implemented and says so.
    #[serde(default)]
    pub granularity: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SimilarParams {
    /// A page to find neighbours of.
    #[serde(default)]
    pub url: Option<String>,
    /// Or a concept to search the cache and the web for.
    #[serde(default)]
    pub concept: Option<String>,
    /// Maximum results. Default 10, capped at 50.
    #[serde(default)]
    pub max_results: Option<usize>,
    /// Search the local cache. Default true.
    #[serde(default)]
    pub include_cache: Option<bool>,
    /// Search the web. Default true.
    #[serde(default)]
    pub include_web: Option<bool>,
    #[serde(default)]
    pub include_domains: Option<Vec<String>>,
    #[serde(default)]
    pub exclude_domains: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CacheParams {
    /// Full-text query over cached page bodies. Terms are AND-ed.
    #[serde(default)]
    pub query: Option<String>,
    /// A GLOB pattern over the normalised URL, e.g. `https://postgresql.org/*`.
    #[serde(default)]
    pub url_pattern: Option<String>,
    /// Only rows fetched after this timestamp (`YYYY-MM-DD` or a full timestamp).
    #[serde(default)]
    pub since: Option<String>,
    /// Delete the matching rows. Refused without at least one filter.
    #[serde(default)]
    pub clear: Option<bool>,
    /// Report counts, bytes and the fetch range instead of rows.
    #[serde(default)]
    pub stats: Option<bool>,
    /// Re-fetch every matching page and report what changed.
    #[serde(default)]
    pub check_changes: Option<bool>,
    /// `fts` (default) or `hybrid`. Hybrid needs an embedding index this build does not
    /// ship, so it falls through to `fts` and says so on stderr.
    #[serde(default)]
    pub mode: Option<String>,
    /// How many rows to return. Default 5.
    #[serde(default)]
    pub limit: Option<usize>,
    /// An aggregate budget for the returned bodies, in cl100k tokens. Rows past it keep
    /// their URL and title with an empty body rather than disappearing.
    #[serde(default)]
    pub max_tokens_out: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct WatchParams {
    /// `create`, `list`, `check`, `pause`, `resume` or `delete`.
    pub action: String,
    /// One URL to watch. Mutually exclusive with `urls`.
    #[serde(default)]
    pub url: Option<String>,
    /// A batch to watch. Mutually exclusive with `url`.
    #[serde(default)]
    pub urls: Option<Vec<String>>,
    /// How often to check, in seconds. Minimum 60.
    #[serde(default)]
    pub interval_seconds: Option<i64>,
    /// A CSS selector to scope the diff to. Persisted; not applied yet.
    #[serde(default)]
    pub selector: Option<String>,
    /// `inline` (default) or a webhook URL that receives each change report.
    #[serde(default)]
    pub notification: Option<String>,
    /// Which job to check, pause, resume or delete.
    #[serde(default)]
    pub job_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ResearchParams {
    /// The question to research. Required.
    pub question: String,
    /// `quick`, `standard` (default) or `comprehensive`.
    #[serde(default)]
    pub depth: Option<String>,
    /// How many sources to keep. Default is the depth's own; the cap is 50.
    #[serde(default)]
    pub max_sources: Option<usize>,
    #[serde(default)]
    pub include_domains: Option<Vec<String>>,
    #[serde(default)]
    pub exclude_domains: Option<Vec<String>>,
    /// An aggregate budget for the report and the evidence, in cl100k tokens.
    #[serde(default)]
    pub max_tokens_out: Option<usize>,
    /// Keep each source's markdown body. Off by default: a research answer is the brief.
    #[serde(default)]
    pub include_full_markdown: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AgentParams {
    /// What to gather. Required.
    pub prompt: String,
    /// Seed URLs. Fetched before anything a search finds, so they survive the page budget.
    #[serde(default)]
    pub urls: Option<Vec<String>>,
    /// A JSON Schema to extract into. Accepted and refused by name: structured extraction is not
    /// implemented in this build, so the response carries a `warning` saying so.
    #[serde(default)]
    pub schema: Option<serde_json::Value>,
    /// Pages to fetch. Default 3, cap 100.
    #[serde(default)]
    pub max_pages: Option<usize>,
    /// Wall clock for the whole run. Default 60000, cap 600000.
    #[serde(default)]
    pub max_time_ms: Option<u64>,
    /// Accepted and ignored: this build sends no MCP progress notifications.
    #[serde(default)]
    pub stream: Option<bool>,
    /// An aggregate budget for the whole response, in cl100k tokens.
    #[serde(default)]
    pub max_tokens_out: Option<usize>,
    /// Keep each source's markdown body. Off by default: the evidence excerpts are the answer's
    /// supporting quotes.
    #[serde(default)]
    pub include_full_markdown: Option<bool>,
    /// Only `numbered` is implemented; the other two are refused by name.
    #[serde(default)]
    pub citation_format: Option<String>,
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
        self.sweep_watch();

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
        self.sweep_watch();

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

    #[tool(
        description = "Extract structured data from one page: metadata (title, description, \
                       author, date, OpenGraph, JSON-LD), one CSS selector's text, or every \
                       table on the page. `schema`, `structured` and `brand` modes are not \
                       implemented and say so instead of returning a different shape."
    )]
    async fn extract(
        &self,
        Parameters(params): Parameters<ExtractParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.sweep_watch();

        let request = ferret_fetch::extract_tool::ExtractRequest {
            url: params.url.clone(),
            mode: params.mode.unwrap_or_default(),
            css_selector: params.css_selector,
            multiple: params.multiple.unwrap_or(false),
        };
        let started = std::time::Instant::now();

        // The page is read through the same fetch path as the `fetch` tool, so the
        // cache, the tiers and the failure vocabulary are shared rather than reinvented.
        let fetch = self
            .fetcher
            .fetch(
                &params.url,
                &FetchRequest {
                    render: false,
                    force_refresh: params.force_refresh.unwrap_or(false),
                    headers: Vec::new(),
                },
            )
            .await;
        if let Some(failure) = &fetch.failure {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                serde_json::to_string_pretty(&failure_for_mcp(failure))
                    .unwrap_or_else(|_| "{}".into()),
            )]));
        }

        // Extraction reads the page's own markup: `metadata` reads `<head>`, which
        // markdown has none of. A rung that cannot produce HTML (a cached row written
        // before raw markup was stored) falls back to the extracted text and is honest
        // about the loss rather than returning an empty metadata object.
        let html = match fetch.raw_html.clone() {
            Some(html) => html,
            None => fetch.payload.markdown.clone(),
        };
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let (extracted, notice) = ferret_fetch::extract_tool::run(&request, &html);
        let mut payload = ferret_fetch::extract_tool::output_for(
            &request,
            extracted,
            elapsed_ms,
            &fetch.payload.url,
        );
        if let Some(notice) = notice {
            // `notice` is in the contract as advisory text; an unimplemented mode is
            // the case it exists for.
            payload.error = None;
            payload.mode = request.mode;
            let mut value = serde_json::to_value(&payload)
                .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
            value["notice"] = serde_json::Value::String(notice);
            return Ok(CallToolResult::success(vec![ContentBlock::text(
                serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into()),
            )]));
        }

        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into()),
        )]))
    }

    #[tool(
        description = "Crawl one origin: breadth- or depth-first from a seed, bounded by \
                       depth and page count, same-origin only, robots.txt respected. \
                       Returns each page's markdown plus the link edges when asked."
    )]
    async fn crawl(
        &self,
        Parameters(params): Parameters<CrawlParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.sweep_watch();

        let strategy = match params.strategy.as_deref() {
            None => ferret_fetch::crawl::Strategy::Bfs,
            Some(raw) => match ferret_fetch::crawl::Strategy::parse(raw) {
                Some(s) => s,
                None => {
                    return Err(ErrorData::invalid_params(
                        format!("unknown strategy {raw:?}; expected bfs or dfs"),
                        None,
                    ));
                }
            },
        };
        let mut request = ferret_fetch::crawl::CrawlRequest::new(params.url);
        request.max_depth = params.max_depth.unwrap_or(2);
        request.max_pages = params.max_pages.unwrap_or(20);
        request.strategy = strategy;
        request.include_patterns = params.include_patterns.unwrap_or_default();
        request.exclude_patterns = params.exclude_patterns.unwrap_or_default();
        request.extract_links = params.extract_links.unwrap_or(false);
        request.force_refresh = params.force_refresh.unwrap_or(false);

        let result = ferret_fetch::crawl::run(&self.fetcher, &request).await;
        let mut value = serde_json::to_value(&result.output)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        if let Some(notice) = result.notice {
            value["notice"] = serde_json::Value::String(notice);
        }
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into()),
        )]))
    }

    #[tool(
        description = "Compare two texts and report what changed: a unified diff, the \
                       changed runs as hunks, or a summary. Each side is markdown or a \
                       URL already in the cache. Runs offline — this is a pure function of \
                       the two inputs."
    )]
    async fn diff(
        &self,
        Parameters(params): Parameters<DiffParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.sweep_watch();

        let granularity = match params.granularity.as_deref() {
            None => ferret_store::diff::Granularity::Line,
            Some(raw) => match ferret_store::diff::Granularity::parse(raw) {
                Some(g) => g,
                None => {
                    return Err(ErrorData::invalid_params(
                        format!("unknown granularity {raw:?}; expected line or word"),
                        None,
                    ));
                }
            },
        };
        let shape = match params.output.as_deref() {
            None => ferret_store::diff::Shape::Unified,
            Some(raw) => match ferret_store::diff::Shape::parse(raw) {
                Some(s) => s,
                None => {
                    return Err(ErrorData::invalid_params(
                        format!("unknown output {raw:?}; expected unified, hunks or summary"),
                        None,
                    ));
                }
            },
        };

        let mut notice = granularity.unimplemented();
        let (Some(old_side), Some(new_side)) = (params.old, params.new) else {
            return Err(ErrorData::invalid_params(
                "both old and new are required, each with markdown or url",
                None,
            ));
        };
        let old = match resolve_side(&self.fetcher, &old_side, "old") {
            Ok(text) => text,
            Err(message) => return Err(ErrorData::invalid_params(message, None)),
        };
        let new = match resolve_side(&self.fetcher, &new_side, "new") {
            Ok(text) => text,
            Err(message) => return Err(ErrorData::invalid_params(message, None)),
        };

        let diff = ferret_store::diff::compute_diff(shape, granularity, &old, &new);
        let mut value = serde_json::to_value(ferret_store::diff::to_output(&diff))
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        if notice.is_none() && shape == ferret_store::diff::Shape::Hunks {
            notice = None;
        }
        if let Some(notice) = notice.take() {
            value["notice"] = serde_json::Value::String(notice.to_string());
        }
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into()),
        )]))
    }

    #[tool(
        description = "Find pages similar to a URL or a concept: full-text over the local \
                       cache fused by reciprocal rank with a web search. Reports which legs \
                       answered and whether semantic matching was available (it is not: no \
                       embedding index in this build)."
    )]
    async fn find_similar(
        &self,
        Parameters(params): Parameters<SimilarParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.sweep_watch();

        if params.url.is_none() && params.concept.is_none() {
            return Err(ErrorData::invalid_params(
                "either url or concept must be provided",
                None,
            ));
        }
        let mut request = ferret_search::similar::SimilarRequest {
            url: params.url,
            concept: params.concept,
            max_results: params.max_results.unwrap_or(10).clamp(1, 50),
            include_cache: params.include_cache.unwrap_or(true),
            include_web: params.include_web.unwrap_or(true),
            include_domains: params.include_domains.unwrap_or_default(),
            exclude_domains: params.exclude_domains.unwrap_or_default(),
        };
        if request
            .concept
            .as_deref()
            .is_some_and(|c| c.trim().is_empty())
        {
            request.concept = None;
        }
        let output =
            ferret_search::similar::run(&request, &self.search, self.fetcher.store()).await;
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&output).unwrap_or_else(|_| "{}".into()),
        )]))
    }

    #[tool(
        description = "The local cache as a surface: full-text search over stored pages, \
                       counts and byte size, a filtered clear, and a change check that \
                       re-fetches each matching page and reports what moved."
    )]
    async fn cache(
        &self,
        Parameters(params): Parameters<CacheParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.sweep_watch();

        let mode = match params.mode.as_deref() {
            None => ferret_fetch::cache_tool::CacheMode::Fts,
            Some(raw) => match ferret_fetch::cache_tool::CacheMode::parse(raw) {
                Some(mode) => mode,
                None => {
                    return Err(ErrorData::invalid_params(
                        format!("unknown mode {raw:?}; expected fts or hybrid"),
                        None,
                    ));
                }
            },
        };
        let request = ferret_fetch::cache_tool::CacheRequest {
            query: params.query,
            url_pattern: params.url_pattern,
            since: params.since,
            clear: params.clear.unwrap_or(false),
            stats: params.stats.unwrap_or(false),
            check_changes: params.check_changes.unwrap_or(false),
            mode,
            limit: params.limit,
            max_tokens_out: params.max_tokens_out,
        };
        let output = ferret_fetch::cache_tool::run(&request, &self.fetcher).await;
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&output).unwrap_or_else(|_| "{}".into()),
        )]))
    }

    #[tool(
        description = "Watch a URL for changes: create, list, check, pause, resume or delete a \
                       job. There is no daemon — a job's check runs when you ask for it, or when \
                       another tool call notices it is overdue. Every mutation says so."
    )]
    async fn watch(
        &self,
        Parameters(params): Parameters<WatchParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let request = ferret_fetch::watch::WatchRequest {
            action: Some(params.action),
            url: params.url,
            urls: params.urls,
            interval_seconds: params.interval_seconds,
            selector: params.selector,
            notification: params.notification,
            job_id: params.job_id,
        };
        match ferret_fetch::watch::run(&request, &self.fetcher).await {
            Ok(outcome) => {
                let mut value = watch_outcome_json(&outcome);
                // A mutation without the caveat looks like a silent no-op write.
                if is_mutation(request.action.as_deref()) {
                    value["notice"] =
                        serde_json::Value::String(ferret_fetch::watch::scheduler_caveat().into());
                }
                Ok(CallToolResult::success(vec![ContentBlock::text(
                    serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into()),
                )]))
            }
            Err(refusal) => Ok(CallToolResult::error(vec![ContentBlock::text(
                serde_json::to_string_pretty(&serde_json::json!({
                    "error": refusal.code,
                    "error_reason": refusal.reason,
                    "stage": refusal.stage,
                    "hint": refusal.hint,
                }))
                .unwrap_or_else(|_| "{}".into()),
            )])),
        }
    }

    #[tool(
        description = "Research a question across the web: decompose it, fan out, gate the \
                       sources, and return a cited brief. No LLM is involved — the report is a \
                       deterministic brief whose structure a host model can write from, and \
                       `sampling_supported` says so."
    )]
    async fn research(
        &self,
        Parameters(params): Parameters<ResearchParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.sweep_watch();
        let config = self.config.clone();
        let request = ferret_research::ResearchRequest {
            question: params.question,
            depth: params.depth,
            max_sources: params.max_sources,
            include_domains: params.include_domains.unwrap_or_default(),
            exclude_domains: params.exclude_domains.unwrap_or_default(),
            max_tokens_out: params.max_tokens_out,
            include_full_markdown: params.include_full_markdown.unwrap_or(false),
        };
        match ferret_research::run(&request, &self.search, &self.fetcher, &config).await {
            Ok(output) => Ok(CallToolResult::success(vec![ContentBlock::text(
                serde_json::to_string_pretty(&research_json(&output))
                    .unwrap_or_else(|_| "{}".into()),
            )])),
            Err(refusal) => Ok(CallToolResult::error(vec![ContentBlock::text(
                serde_json::to_string_pretty(&serde_json::json!({
                    "report": "",
                    "citations": [],
                    "sources": [],
                    "sub_queries": [],
                    "depth": request.depth.clone().unwrap_or_else(|| "standard".into()),
                    "total_time_ms": 0,
                    "sampling_supported": false,
                    "error": refusal.reason,
                }))
                .unwrap_or_else(|_| "{}".into()),
            )])),
        }
    }

    #[tool(
        description = "Gather data across the web for a prompt: plan searches, fetch pages, and \
                       report what was found with one quotable piece of evidence per source. No \
                       LLM is involved — the result is a listing of the gathered sources, and \
                       `sampling_supported` is always false, so a caller can tell prose composed \
                       by a model from prose assembled by a program. `schema` and `citation_format` \
                       other than `numbered` are refused by name, not silently ignored."
    )]
    async fn agent(
        &self,
        Parameters(params): Parameters<AgentParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.sweep_watch();
        let request = ferret_agent::AgentRequest {
            prompt: params.prompt,
            urls: params.urls.unwrap_or_default(),
            max_pages: params.max_pages,
            max_time_ms: params.max_time_ms,
            schema: params.schema,
            max_tokens_out: params.max_tokens_out,
            include_full_markdown: params.include_full_markdown.unwrap_or(false),
            stream: params.stream.unwrap_or(false),
            citation_format: params.citation_format,
        };
        if let Err(refusal) = ferret_agent::validate(&request, &self.config) {
            return Err(ErrorData::invalid_params(
                refusal.reason.clone(),
                refusal.hint.map(serde_json::Value::String),
            ));
        }
        let output = ferret_agent::run(&request, &self.search, &self.fetcher).await;
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&output.to_wire()).unwrap_or_else(|_| "{}".into()),
        )]))
    }
}

/// Actions that change stored state, and therefore carry the scheduler caveat.
pub fn is_mutation(action: Option<&str>) -> bool {
    matches!(action, Some("create" | "delete" | "pause" | "resume"))
}

/// The wire form of a `watch` answer, without decisions about `notice`.
pub fn watch_outcome_json(outcome: &ferret_fetch::watch::WatchOutcome) -> serde_json::Value {
    let mut value = serde_json::json!({
        "jobs": outcome.jobs.iter().map(watch_job_json).collect::<Vec<_>>(),
    });
    if let Some(job) = &outcome.job {
        value["job"] = watch_job_json(job);
    }
    if let Some(changes) = &outcome.changes_since_last {
        value["changes_since_last"] = serde_json::Value::Array(
            changes
                .iter()
                .map(|report| {
                    let mut entry = serde_json::json!({
                        "url": report.url,
                        "changed": report.changed,
                    });
                    if let Some(hash) = &report.current_hash {
                        entry["current_hash"] = serde_json::Value::String(hash.clone());
                    }
                    if let Some(hash) = &report.previous_hash {
                        entry["previous_hash"] = serde_json::Value::String(hash.clone());
                    }
                    if let Some(summary) = &report.diff_summary {
                        entry["diff_summary"] = serde_json::Value::String(summary.clone());
                    }
                    if let Some(error) = &report.error {
                        entry["error"] = serde_json::Value::String(error.clone());
                    }
                    entry
                })
                .collect(),
        );
    }
    value
}

/// One job, in the wire's field order and with absence rather than nulls.
pub fn watch_job_json(job: &ferret_store::WatchJob) -> serde_json::Value {
    let mut value = serde_json::json!({
        "id": job.id,
        "url": job.url,
        "interval_seconds": job.interval_seconds,
        "status": job.status.as_str(),
        "notification": job.notification,
        "created_at": job.created_at,
        "staleness_seconds": job.staleness_seconds,
    });
    if let Some(selector) = &job.selector {
        value["selector"] = serde_json::Value::String(selector.clone());
    }
    if let Some(at) = job.last_check_at {
        value["last_check_at"] = serde_json::Value::from(at);
    }
    if let Some(hash) = &job.last_content_hash {
        value["last_content_hash"] = serde_json::Value::String(hash.clone());
    }
    value
}

/// The wire form of a research answer.
pub fn research_json(output: &ferret_research::ResearchOutput) -> serde_json::Value {
    let mut value = serde_json::json!({
        "report": output.report,
        "citations": output.citations.iter().map(|c| serde_json::json!({
            "index": c.index,
            "url": c.url,
            "title": c.title,
            "snippet": c.snippet,
        })).collect::<Vec<_>>(),
        "sources": output.sources.iter().map(|s| {
            let mut source = serde_json::json!({
                "url": s.url,
                "title": s.title,
                "markdown_content": s.markdown,
                "relevance_score": s.relevance_score,
                "fetched": s.fetched,
            });
            if let Some(error) = &s.fetch_error {
                source["fetch_error"] = serde_json::Value::String(error.clone());
            }
            if let Some(level) = &s.content_level {
                source["content_completeness"] = serde_json::json!({ "level": level });
            }
            source
        }).collect::<Vec<_>>(),
        "sub_queries": output.sub_queries,
        "depth": output.depth,
        "total_time_ms": output.total_time_ms,
        "sampling_supported": output.sampling_supported,
    });
    if !output.evidence.is_empty() {
        value["evidence"] =
            serde_json::Value::Array(output.evidence.iter().map(|i| i.to_json()).collect());
    }
    if !output.rejected_sources.is_empty() {
        value["rejected_sources"] = serde_json::Value::Array(
            output
                .rejected_sources
                .iter()
                .map(|rejected| {
                    serde_json::json!({
                        "url": rejected.url,
                        "reason": rejected.reason.as_str(),
                        "stage": rejected.stage.as_str(),
                    })
                })
                .collect(),
        );
    }
    if let Some(brief) = &output.brief {
        value["brief"] = brief_json(brief);
    }
    value
}

/// The brief, in the shape `contracts/fields.md` describes.
pub fn brief_json(brief: &ferret_research::brief::Brief) -> serde_json::Value {
    let mut sections = serde_json::json!({
        "overview": {
            "key_findings": brief.key_findings.iter().take(5).collect::<Vec<_>>(),
            "cross_references": brief.cross_references.iter().map(|reference| {
                serde_json::json!({
                    "finding": reference.finding,
                    "source_indices": reference.source_indices,
                    "confidence": reference.confidence.as_str(),
                })
            }).collect::<Vec<_>>(),
        },
        "gaps": brief.gaps.iter().map(|gap| match gap {
            ferret_research::brief::Gap::Uncovered(text) => serde_json::Value::String(text.clone()),
            ferret_research::brief::Gap::Entity { entity, reason } => {
                serde_json::json!({ "entity": entity, "reason": reason })
            }
        }).collect::<Vec<_>>(),
    });
    if let Some(comparison) = &brief.comparison {
        sections["comparison"] = serde_json::json!({
            "entities": comparison.entities,
            "comparison_points": comparison.comparison_points,
            "tradeoffs": comparison.tradeoffs.iter().map(|tradeoff| {
                serde_json::json!({
                    "text": tradeoff.text,
                    "source_index": tradeoff.source_index,
                    "term": tradeoff.term,
                })
            }).collect::<Vec<_>>(),
        });
    }
    serde_json::json!({
        "topics": brief.topics,
        "highlights": brief.highlights.iter().map(|highlight| serde_json::json!({
            "text": highlight.text,
            "source_index": highlight.source_index,
            "relevance_score": highlight.relevance_score,
            "source_url": highlight.source_url,
            "source_title": highlight.source_title,
            "section_heading": highlight.section_heading,
            "source_span": { "start": highlight.span_start, "end": highlight.span_end },
        })).collect::<Vec<_>>(),
        "key_findings": brief.key_findings,
        "key_finding_sources": brief.key_finding_sources,
        "per_source_char_cap": brief.per_source_char_cap,
        "total_sources_char_cap": brief.total_sources_char_cap,
        "sections": sections,
        "query_type": brief.query_type.as_str(),
    })
}

/// A side of a diff: the inline text, or a URL's cached capture.
fn resolve_side(fetcher: &Fetcher, side: &DiffSide, label: &str) -> Result<String, String> {
    if let Some(markdown) = &side.markdown {
        return Ok(markdown.clone());
    }
    let Some(url) = &side.url else {
        return Err(format!("{label}.markdown or {label}.url is required"));
    };
    let store = fetcher
        .store()
        .ok_or_else(|| "the cache is disabled, so a diff by URL has nothing to read".to_string())?;
    match store.get_content(url) {
        Ok(Some(row)) => Ok(row.markdown.unwrap_or_default()),
        Ok(None) => Err(format!(
            "no cached content for {url}. Run `fetch` or `crawl` first, or pass the markdown directly"
        )),
        Err(e) => Err(format!("could not read the cache: {e}")),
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
        ToolSummary {
            name: "extract",
            description: "Structured extraction from one URL: metadata, CSS selectors or tables.",
            input_schema: serde_json::to_value(schemars::schema_for!(ExtractParams))
                .unwrap_or(serde_json::Value::Null),
        },
        ToolSummary {
            name: "crawl",
            description: "Breadth- or depth-first crawl of one origin, robots-aware, \
                          returning extracted pages.",
            input_schema: serde_json::to_value(schemars::schema_for!(CrawlParams))
                .unwrap_or(serde_json::Value::Null),
        },
        ToolSummary {
            name: "diff",
            description: "Compare two cached captures, or two texts, as a unified diff, \
                          hunks or a summary. Runs offline.",
            input_schema: serde_json::to_value(schemars::schema_for!(DiffParams))
                .unwrap_or(serde_json::Value::Null),
        },
        ToolSummary {
            name: "find-similar",
            description: "Pages similar to a URL or a concept, fused from the cache and the \
                          web by reciprocal rank.",
            input_schema: serde_json::to_value(schemars::schema_for!(SimilarParams))
                .unwrap_or(serde_json::Value::Null),
        },
        ToolSummary {
            name: "cache",
            description: "Search, count, clear and change-check the local cache.",
            input_schema: serde_json::to_value(schemars::schema_for!(CacheParams))
                .unwrap_or(serde_json::Value::Null),
        },
        ToolSummary {
            name: "watch",
            description: "Watch a URL for changes: create, list, check, pause, resume, delete.",
            input_schema: serde_json::to_value(schemars::schema_for!(WatchParams))
                .unwrap_or(serde_json::Value::Null),
        },
        ToolSummary {
            name: "research",
            description: "Research a question: decompose, fan out, gate, and return a cited brief.",
            input_schema: serde_json::to_value(schemars::schema_for!(ResearchParams))
                .unwrap_or(serde_json::Value::Null),
        },
        ToolSummary {
            name: "agent",
            description: "Plan searches, fetch pages, and report what was found with one \
                          quotable piece of evidence per source. No LLM: `sampling_supported` is \
                          false and the result is a listing, not prose.",
            input_schema: serde_json::to_value(schemars::schema_for!(AgentParams))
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
        assert_eq!(
            catalogue.len(),
            10,
            "the reference ships 10 tools and this build ships {} — the whole surface. The count \
             is asserted so a forgotten catalogue entry cannot look like a finished surface, and \
             so a tool lost to a refactor is a failing test rather than a quieter catalogue",
            catalogue.len()
        );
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
