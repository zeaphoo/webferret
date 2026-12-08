//! The MCP surface: two tools, schemas derived from Rust types, failures as stage
//! envelopes.
//!
//! Deliberately thin. It converts a request into a service call and a result into
//! content blocks; every decision about *what* the answer is already happened
//! below. The one thing it owns is the projection difference the reference spreads
//! across two files (`warning` -> `notice`), which lives in `ferret_core::surface`.

use std::sync::Arc;

use ferret_core::Vertical;
use ferret_fetch::Fetcher;
use ferret_search::SearchService;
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
  per-result score decomposition. `search_depth` picks the work: `ultra-fast` is
  the answer cache only, `fast` never reads a page, `balanced` is the default, and
  `deep` reads the top result pages. Set `read: N` (0-3) or `include_full_markdown`
  to get `evidence[]` with verbatim excerpts and byte-exact source spans plus
  `citations[]`. Narrow with `include_domains`/`exclude_domains`, `exact_match`,
  `from_date`/`to_date` or `time_range`.
- `fetch` retrieves one page and returns markdown, metadata and links. It reports
  which tier served the bytes, can return one heading's section (`section`), cut at a
  paragraph boundary (`max_content_chars`), serve only the stored copy (`mode: cache`),
  and reads PDFs as text.
- `extract` reads one page in a named shape: `metadata`, `selector`, `tables`, `structured`
  (definitions, charts, key-value pairs and JSON-LD at once), `brand`, or `schema` with a
  `named_schema` (Article, Recipe, Product, CodeSnippet, Paper, EventListing, JobPosting).
- `crawl` walks one origin breadth- or depth-first, can seed from the site's sitemaps
  (`strategy: sitemap|auto`) or answer with URLs only (`strategy: map`), respects
  robots.txt, paces requests per origin and revalidates with stored ETags.
- `diff` compares two captures or two texts as a unified diff, hunks or a summary.
  It is a pure function of its inputs and needs no network.
- `find-similar` fuses a local full-text pass with a web search by reciprocal rank,
  plus a vector leg when an embedding service is configured and `ferret embed` has
  filled the local table. `embedding_available` says which answer it is.
- `cache` searches, counts, clears and change-checks the local store. A change check
  re-fetches each matching page and reports what moved.
- `watch` registers a URL with an interval and reports what changed. There is no daemon:
  a check runs when you ask, or when another tool call notices the job is overdue.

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
    /// How much work this call may do. Defaults to `balanced`.
    ///
    /// `ultra-fast` serves the answer cache only; a miss is an empty response with a
    /// notice. `fast` dispatches the engines and never reads a page. `balanced` is the
    /// full ranking. `deep` reads the top result pages for evidence.
    #[serde(default)]
    pub search_depth: Option<ferret_core::SearchDepth>,
    /// `evidence` (default) or `stream_answer`.
    #[serde(default)]
    pub format: Option<String>,
    /// Read the named top N result pages and return `evidence[]` plus `citations[]`.
    ///
    /// `0` turns reading off; the maximum is 3. Fast and ultra-fast tiers never read,
    /// and say so in `notice` when this is set.
    #[serde(default)]
    pub read: Option<usize>,
    /// Cap the pages an implied read (`deep`, `include_full_markdown`) opens. Default 3,
    /// maximum 20.
    #[serde(default)]
    pub max_fetches: Option<usize>,
    /// Attach each read page's markdown as `results[].markdown_content`. Implies reading.
    #[serde(default)]
    pub include_full_markdown: Option<bool>,
    /// Budget for page text: evidence excerpts and full markdown each stay within it.
    #[serde(default)]
    pub max_tokens_out: Option<usize>,
    /// Keep only results on these hosts (apex or subdomain).
    #[serde(default)]
    pub include_domains: Option<Vec<String>>,
    /// Drop results on these hosts. An exclude wins over an include.
    #[serde(default)]
    pub exclude_domains: Option<Vec<String>>,
    /// Inclusive `YYYY-MM-DD` lower bound on a result's publication date.
    #[serde(default)]
    pub from_date: Option<String>,
    /// Inclusive `YYYY-MM-DD` upper bound on a result's publication date.
    #[serde(default)]
    pub to_date: Option<String>,
    /// Coarse relative date window, resolved to `from_date` against the current UTC day:
    /// `day`, `week`, `month` or `year`.
    #[serde(default)]
    pub time_range: Option<ferret_core::TimeRange>,
    /// Require the query's phrase (the first quoted run, or the whole query) in each
    /// result's title or snippet.
    #[serde(default)]
    pub exact_match: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct FetchParams {
    /// Absolute URL to fetch.
    pub url: String,
    /// Force browser rendering, skipping the cheap tiers.
    #[serde(default)]
    pub render_js: Option<bool>,
    /// `default`, `cache` (serve the stored copy, stale or not, and never dial) or `stealth`
    /// (recognised and refused: this build ships no stealth browser).
    #[serde(default)]
    pub mode: Option<ferret_core::FetchMode>,
    /// Return only the section under this markdown heading. A section that is not found empties
    /// the body and reports `metadata.section_matched: false`.
    #[serde(default)]
    pub section: Option<String>,
    /// Which match to take when several headings share the section text. Default 0.
    #[serde(default)]
    pub section_index: Option<usize>,
    /// Cut the markdown at this many characters, preferring a paragraph or heading boundary.
    #[serde(default)]
    pub max_content_chars: Option<usize>,
    /// Truncate the markdown to this many characters (a hard slice; prefer `max_content_chars`).
    #[serde(default)]
    pub max_chars: Option<usize>,
    /// Read the page again instead of serving a stored capture, then replace it.
    #[serde(default)]
    pub force_refresh: Option<bool>,
    /// Browser actions to run before the body is read, in order: `click`, `type`, `wait`,
    /// `wait_for`, `scroll`, `screenshot`. Any action forces the browser tier.
    #[serde(default)]
    pub actions: Option<Vec<ferret_core::types::fetch::BrowserAction>>,
    /// Capture a full-page PNG and return it base64-encoded as `screenshot`.
    #[serde(default)]
    pub screenshot: Option<bool>,
    /// Use the session configured by `FERRET_AUTH_STATE_PATH` or `FERRET_CDP_URL`.
    #[serde(default)]
    pub use_auth: Option<bool>,
    /// Budget for the returned markdown, in cl100k tokens.
    #[serde(default)]
    pub max_tokens_out: Option<usize>,
}

pub mod handlers;

pub use handlers::{Failure, Reply};

/// The server. Holds the two services; the tool bodies live in [`handlers`].
///
/// There used to be a third field, the configuration, because `research` and `agent` needed it —
/// one for its token budget, the other for the private-LAN policy. Both tools are gone, and a field
/// nothing reads is storage kept on the strength of a guess about the future.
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
    /// Which extraction to run: `metadata`, `selector`, `tables`, `structured`, `brand`, `site`,
    /// or `schema` with `named_schema`. `site` reads GitHub, Stack Exchange, documentation, Reddit,
    /// YouTube and Amazon pages in their own shape. A caller-supplied JSON Schema (`schema`
    /// without `named_schema`) is not implemented and says so.
    #[serde(default)]
    pub mode: Option<ferret_core::ExtractMode>,
    /// CSS selector, required by `mode: selector`.
    #[serde(default)]
    pub css_selector: Option<String>,
    /// Return every match of the selector instead of the first.
    #[serde(default)]
    pub multiple: Option<bool>,
    /// A known shape for `mode: schema`: `Article`, `Recipe`, `Product`, `CodeSnippet`,
    /// `Paper`, `EventListing` or `JobPosting`. Heuristic; no JSON Schema and no model.
    #[serde(default)]
    pub named_schema: Option<String>,
    /// Read the page again instead of using a stored capture.
    #[serde(default)]
    pub force_refresh: Option<bool>,
    /// Budget for the extracted data, in cl100k tokens. Trailing table rows or selector
    /// matches are dropped past it, and the response says it was truncated.
    #[serde(default)]
    pub max_tokens_out: Option<usize>,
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
    /// `bfs` (default), `dfs`, `sitemap` (seed from the site's sitemaps), `map` (URLs
    /// only) or `auto` (sitemaps when they answer, link traversal otherwise).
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
    /// Aggregate budget for every page body, in cl100k tokens. A page past the budget
    /// keeps its URL and title with an empty body.
    #[serde(default)]
    pub max_tokens_out: Option<usize>,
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
    /// `fts` (default) or `hybrid`. Hybrid needs a configured embedding service and a
    /// filled vector table (`ferret embed`), and falls through to `fts` otherwise.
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
    /// A CSS selector scoping each check to the matching subtree(s). Applied to the page's
    /// markup; a selector that matches nothing is reported as a failed check rather than an
    /// empty diff.
    #[serde(default)]
    pub selector: Option<String>,
    /// `inline` (default) or a webhook URL that receives each change report.
    #[serde(default)]
    pub notification: Option<String>,
    /// Which job to check, pause, resume or delete.
    #[serde(default)]
    pub job_id: Option<String>,
}

#[tool_router]
impl WebferretServer {
    #[tool(
        description = "Multi-engine web search with weighted rank fusion, a per-result score \
                       decomposition, domain/date/exact-phrase narrows, and an optional page-reading \
                       pass (`read: N`, `deep`, `include_full_markdown`) that returns verbatim \
                       evidence with byte-exact source spans and citations."
    )]
    async fn search(
        &self,
        Parameters(params): Parameters<SearchParams>,
    ) -> Result<CallToolResult, ErrorData> {
        render(self.search_json(params).await)
    }

    #[tool(
        description = "Fetch one URL and return clean markdown, metadata and links. Reports \
                       which tier served the bytes; a `browser_unavailable` failure means this \
                       host cannot render, not that the page is broken. `section` returns one \
                       heading's subtree, `max_content_chars` cuts at a boundary, `mode: cache` \
                       never dials, and a PDF is returned as its text. In the browser tier, \
                       `actions` clicks/types/waits/scrolls/uploads/drags/downloads before the read, \
                       `screenshot` returns a full-page PNG, and `use_auth` runs inside the \
                       configured session. An optional TLS-impersonation rung and a per-domain \
                       routing memory decide where the read starts; the method is reported."
    )]
    async fn fetch(
        &self,
        Parameters(params): Parameters<FetchParams>,
    ) -> Result<CallToolResult, ErrorData> {
        render(self.fetch_json(params).await)
    }

    #[tool(
        description = "Extract structured data from one page: metadata, one CSS selector, every \
                       table, a combined structured view, brand identity, or a known shape \
                       (`named_schema`) via `mode: schema`. A caller-supplied JSON Schema is not \
                       implemented and says so instead of returning a different shape."
    )]
    async fn extract(
        &self,
        Parameters(params): Parameters<ExtractParams>,
    ) -> Result<CallToolResult, ErrorData> {
        render(self.extract_json(params).await)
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
        render(self.crawl_json(params).await)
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
        render(self.diff_json(params).await)
    }

    #[tool(
        description = "Find pages similar to a URL or a concept: full-text over the local \
                       cache fused by reciprocal rank with a web search, and a vector leg \
                       when an embedding service is configured and backfilled. Reports which \
                       legs answered and whether semantic matching was available."
    )]
    async fn find_similar(
        &self,
        Parameters(params): Parameters<SimilarParams>,
    ) -> Result<CallToolResult, ErrorData> {
        render(self.find_similar_json(params).await)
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
        render(self.cache_json(params).await)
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
        render(self.watch_json(params).await)
    }
}

/// Render a handler's reply into the MCP envelope.
///
/// The mapping is the whole reason the handlers return a [`Reply`] instead of a
/// `CallToolResult`: MCP puts a tool-level failure in a *content block* flagged as an error, so a
/// client still receives the body that explains it, while an unparseable request is a protocol
/// error. REST renders the same [`Reply`] as a status code plus a body.
fn render(reply: Result<Reply, Failure>) -> Result<CallToolResult, ErrorData> {
    match reply {
        Ok(reply) => {
            let blocks = vec![ContentBlock::text(
                serde_json::to_string_pretty(&reply.value).unwrap_or_else(|_| "{}".into()),
            )];
            Ok(if reply.is_error {
                CallToolResult::error(blocks)
            } else {
                CallToolResult::success(blocks)
            })
        }
        Err(Failure::InvalidParams { message, data }) => {
            Err(ErrorData::invalid_params(message, data))
        }
        Err(Failure::Internal(message)) => Err(ErrorData::internal_error(message, None)),
    }
}

/// Call a tool by name with a JSON body, for a surface that is not MCP.
///
/// The body is deserialised into the same `*Params` type the MCP tool registers, so REST cannot
/// accept a shape the MCP surface would reject: one set of request types, two transports.
pub async fn call_tool_json(
    server: &WebferretServer,
    name: &str,
    body: serde_json::Value,
) -> Result<Reply, Failure> {
    macro_rules! dispatch {
        ($($tool:literal => $params:ty, $field:ident;)*) => {
            match name {
                $(
                    $tool => {
                        let params: $params = serde_json::from_value(body).map_err(|e| {
                            Failure::invalid_params(format!(
                                "Schema validation failed at {}: {}. Check the request against the \
                                 tool input schema.",
                                instance_path(&e),
                                e
                            ))
                        })?;
                        server.$field(params).await
                    }
                )*
                other => Err(Failure::invalid_params(format!(
                    "Unknown tool \"{other}\"."
                ))),
            }
        };
    }
    dispatch!(
        "search" => SearchParams, search_json;
        "fetch" => FetchParams, fetch_json;
        "extract" => ExtractParams, extract_json;
        "crawl" => CrawlParams, crawl_json;
        "diff" => DiffParams, diff_json;
        "find_similar" => SimilarParams, find_similar_json;
        "cache" => CacheParams, cache_json;
        "watch" => WatchParams, watch_json;
    )
}

/// The field a serde error points at, rendered as a JSON pointer so REST's message can name the
/// same place the reference's ajv message does (`/old`, not `old`).
fn instance_path(error: &serde_json::Error) -> String {
    let raw = error.to_string();
    // serde_json's message is `… at line L column C`; the *field* is what a caller can act on and
    // the JSON body is what REST already has, so the path is recovered from the parameter type
    // name when serde does not name a field.
    match raw.split(" at line ").next() {
        Some(head) if head.contains("missing field") => {
            let field = head.split('`').nth(1).unwrap_or("(root)").to_string();
            format!("/{field}")
        }
        _ => "/(root)".to_string(),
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

/// A side of a diff: the inline text, or a URL's cached capture.
pub(crate) fn resolve_side(
    fetcher: &Fetcher,
    side: &DiffSide,
    label: &str,
) -> Result<String, String> {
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
            description: "Multi-engine web search with weighted rank fusion, a per-result \
                          score decomposition, domain/date/exact-phrase narrows, and an \
                          optional page-reading pass that returns evidence and citations.",
            input_schema: serde_json::to_value(schemars::schema_for!(SearchParams))
                .unwrap_or(serde_json::Value::Null),
        },
        ToolSummary {
            name: "fetch",
            description: "Fetch one URL as clean markdown, metadata and links; one section, a \
                          boundary cut, cache-only, or PDF text on request.",
            input_schema: serde_json::to_value(schemars::schema_for!(FetchParams))
                .unwrap_or(serde_json::Value::Null),
        },
        ToolSummary {
            name: "extract",
            description: "Structured extraction from one URL: metadata, CSS selectors, tables, \
                          a combined structured view, brand identity, or a known named shape.",
            input_schema: serde_json::to_value(schemars::schema_for!(ExtractParams))
                .unwrap_or(serde_json::Value::Null),
        },
        ToolSummary {
            name: "crawl",
            description: "Crawl one origin: BFS, DFS, sitemap-seeded or URL-only map, \
                          robots-aware and rate-limited, returning extracted pages.",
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
            8,
            "the reference ships 10 tools and this build ships {} — `research` and `agent` were \
             removed (openspec: m10-drop-research-agent). The count is asserted so a forgotten \
             catalogue entry cannot look like a finished surface, and so a tool appearing or \
             disappearing is a failing test rather than a quieter catalogue",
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
