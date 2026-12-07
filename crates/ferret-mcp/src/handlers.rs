//! The ten tool handlers, as functions that return JSON.
//!
//! Every surface — MCP over stdio, and REST under `ferret serve` — calls these. They live here
//! rather than inside the `#[tool]` methods because the two surfaces disagree about almost
//! everything *around* a tool call and about nothing *inside* one:
//!
//! | | MCP | REST |
//! |---|---|---|
//! | success | a text content block | a 200 with the JSON body |
//! | a tool-level failure | a content block flagged as an error | a 4xx/5xx with the same body |
//! | an unparseable request | a protocol-level invalid-params error | a 400 with `stage: validate` |
//! | `search` with `status: failed` | still an error block | 502 |
//!
//! A tool body that returned `CallToolResult` could only ever serve one of those surfaces, and a
//! second copy of these 500 lines for REST is how the two surfaces come to disagree about what a
//! tool does. So the bodies return a [`Reply`] — a JSON value and whether it is a failure — and each
//! surface renders that into its own envelope.

use serde_json::Value;

use ferret_core::error::ToolError;
use ferret_core::surface::{failure_for_mcp, search_for_mcp, search_for_stream};
use ferret_fetch::FetchRequest;
use ferret_search::SearchRequest;

use crate::{
    CacheParams, CrawlParams, DiffParams, ExtractParams, FetchParams, QueryInput, SearchParams,
    SimilarParams, WatchParams, WebferretServer, is_mutation, resolve_side, watch_outcome_json,
};

/// A tool's answer: the payload a caller sees, and whether it is a failure.
///
/// `is_error` is not derived from the presence of an `error` field: several tools report a failure
/// in prose while the payload stays a complete, well-formed document (`research` refuses with a full
/// empty brief so a caller's parser keeps working, and `search` reports `status: failed` alongside
/// the telemetry that explains it). Deriving it would make those two tools' contracts a lie.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub value: Value,
    pub is_error: bool,
}

impl Reply {
    pub fn ok(value: Value) -> Self {
        Self {
            value,
            is_error: false,
        }
    }

    /// A failure the tool itself reported, with the body the caller should still see.
    pub fn error(value: Value) -> Self {
        Self {
            value,
            is_error: true,
        }
    }
}

/// A request that could not become a tool call at all.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// The caller's input is wrong: an unknown enum value, a missing required field, a body that is
    /// not JSON. REST renders this as `400 invalid_input` with `stage: validate`; MCP renders it as
    /// a protocol-level invalid-params error, which is what it has always done.
    InvalidParams {
        message: String,
        data: Option<Value>,
    },
    /// Something broke while serving a valid request.
    Internal(String),
}

impl Failure {
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::InvalidParams {
            message: message.into(),
            data: None,
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal(message.into())
    }

    /// The machine code REST maps to an HTTP status, and MCP puts in the protocol error.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidParams { .. } => "invalid_input",
            Self::Internal(_) => "internal_error",
        }
    }

    /// The sentence a caller reads.
    pub fn message(&self) -> String {
        match self {
            Self::InvalidParams { message, .. } => message.clone(),
            Self::Internal(message) => message.clone(),
        }
    }
}

impl From<ToolError> for Failure {
    fn from(error: ToolError) -> Self {
        Self::Internal(error.reason)
    }
}

impl WebferretServer {
    pub async fn search_json(&self, params: SearchParams) -> Result<Reply, Failure> {
        self.sweep_watch();

        let queries = match params.query {
            QueryInput::One(q) => vec![q],
            QueryInput::Many(qs) => ferret_search::fanout::normalize_queries(&qs),
        };
        if queries.is_empty() {
            return Err(Failure::invalid_params(
                "query must contain at least one non-empty string",
            ));
        }
        let depth = params.search_depth.unwrap_or_default();
        if let Some(read) = params.read {
            ferret_fetch::page_read::validate_read(read).map_err(Failure::invalid_params)?;
        }
        if params.time_range.is_some() && (params.from_date.is_some() || params.to_date.is_some()) {
            return Err(Failure::invalid_params(
                "time_range cannot be combined with from_date or to_date; use one form",
            ));
        }
        for (field, value) in [
            ("from_date", &params.from_date),
            ("to_date", &params.to_date),
        ] {
            if let Some(value) = value
                && !ferret_search::filters::is_valid_date(value)
            {
                return Err(Failure::invalid_params(format!(
                    "{field} must be YYYY-MM-DD; got {value:?}"
                )));
            }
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
        request.depth = depth;
        request.include_domains = params.include_domains.unwrap_or_default();
        request.exclude_domains = params.exclude_domains.unwrap_or_default();
        request.exact_match = params.exact_match.unwrap_or(false);
        request.from_date = params.from_date.or_else(|| {
            params
                .time_range
                .map(ferret_search::filters::from_date_for_time_range)
        });
        request.to_date = params.to_date;

        let mut output = self.search.search(request).await;

        // Reading is a second tier. The search crate has no dependency on the fetch crate
        // precisely so this cannot happen by accident (see the dependency-graph test).
        let include_full_markdown = params.include_full_markdown.unwrap_or(false);
        let plan = ferret_fetch::page_read::plan(
            depth,
            params.read,
            include_full_markdown,
            params.max_fetches,
        );
        if plan.read {
            let query = output.query.clone();
            ferret_fetch::page_read::enrich(
                &mut output,
                &self.fetcher,
                &query,
                &ferret_fetch::page_read::ReadOptions {
                    plan,
                    include_full_markdown,
                    max_tokens_out: params.max_tokens_out,
                },
            )
            .await;
        } else if (params.read.unwrap_or(0) > 0 || include_full_markdown) && !depth.reads_pages() {
            // An explicit request the tier cannot honour is labelled, not silently ignored.
            let note = format!(
                "search_depth={} does not read result pages; use balanced or deep to use \
                 read or include_full_markdown",
                depth.as_str()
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
        Ok(Reply {
            value: payload,
            // `failed` is the only status that is a failure; `partial` and `empty` are answers.
            is_error: output.status == ferret_core::SearchStatus::Failed,
        })
    }

    pub async fn fetch_json(&self, params: FetchParams) -> Result<Reply, Failure> {
        self.sweep_watch();

        let mode = params.mode.unwrap_or_default();
        if mode == ferret_core::FetchMode::Stealth {
            return Err(Failure::invalid_params(
                "mode=stealth is not available in this build: the managed browser has no \
                 fingerprint hardening. Use render_js for a rendered read.",
            ));
        }
        let actions = params.actions.clone().unwrap_or_default();
        let screenshot = params.screenshot.unwrap_or(false);
        let use_auth = params.use_auth.unwrap_or(false);
        if mode == ferret_core::FetchMode::Cache {
            // A stored body cannot be clicked, screenshotted, or read through a borrowed session.
            // Refusing is the only answer that does not silently do something else.
            if !actions.is_empty() || screenshot || use_auth {
                return Err(Failure::invalid_params(
                    "mode=cache serves a stored copy: it cannot run actions, take a screenshot, \
                     or use an authenticated session",
                ));
            }
        }
        let request = FetchRequest {
            render: params.render_js.unwrap_or(false),
            force_refresh: params.force_refresh.unwrap_or(false),
            headers: Vec::new(),
            actions,
            screenshot,
            use_auth,
            stealth: mode == ferret_core::FetchMode::Stealth,
        };
        let outcome = if mode == ferret_core::FetchMode::Cache {
            // `cache` is a promise not to dial, so it bypasses the ladder entirely.
            self.fetcher.cache_only(&params.url)
        } else {
            self.fetcher.fetch(&params.url, &request).await
        };

        if let Some(failure) = &outcome.failure {
            // Over MCP a failure is a stage envelope, not the payload. The payload
            // is discarded here on purpose.
            let envelope = failure_for_mcp(failure);
            return Ok(Reply::error(envelope));
        }

        let mut payload = outcome.payload;
        ferret_fetch::fetch_view::apply(
            &mut payload,
            &ferret_fetch::fetch_view::ViewOptions {
                section: params.section,
                section_index: params.section_index.unwrap_or(0),
                max_content_chars: params.max_content_chars,
            },
        );
        if let Some(max) = params.max_chars {
            payload.markdown = payload.markdown.chars().take(max).collect();
        }
        if let Some(max) = params.max_tokens_out {
            payload.markdown = ferret_core::tokens::truncate_by_tokens(&payload.markdown, max);
        }

        Ok(Reply::ok(
            serde_json::to_value(&payload).map_err(|e| Failure::internal(e.to_string()))?,
        ))
    }

    pub async fn extract_json(&self, params: ExtractParams) -> Result<Reply, Failure> {
        self.sweep_watch();

        let mode = params.mode.unwrap_or_default();
        if let Some(name) = params.named_schema.as_deref() {
            if ferret_fetch::named_schema::canonical(name).is_none() {
                return Err(Failure::invalid_params(format!(
                    "unknown named_schema {name:?}; valid values: {}",
                    ferret_fetch::named_schema::NAMES.join(", ")
                )));
            }
            if mode != ferret_core::ExtractMode::Schema {
                return Err(Failure::invalid_params("named_schema requires mode=schema"));
            }
        }
        let request = ferret_fetch::extract_tool::ExtractRequest {
            url: params.url.clone(),
            mode,
            css_selector: params.css_selector,
            multiple: params.multiple.unwrap_or(false),
            named_schema: params.named_schema,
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

                    ..FetchRequest::default()
                },
            )
            .await;
        if let Some(failure) = &fetch.failure {
            return Ok(Reply::error(failure_for_mcp(failure)));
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
        if let Some(max) = params.max_tokens_out
            && ferret_fetch::extract_tool::apply_budget(&mut payload.data, max)
        {
            payload.truncated = Some(true);
            payload.warnings = Some(vec![format!(
                "output trimmed to fit max_tokens_out: {max} tokens"
            )]);
        }
        if let Some(notice) = notice {
            // `notice` is in the contract as advisory text; an unimplemented mode is
            // the case it exists for.
            payload.error = None;
            payload.mode = request.mode;
            let mut value =
                serde_json::to_value(&payload).map_err(|e| Failure::internal(e.to_string()))?;
            value["notice"] = serde_json::Value::String(notice);
            return Ok(Reply::ok(value));
        }

        Ok(Reply::ok(
            serde_json::to_value(&payload).map_err(|e| Failure::internal(e.to_string()))?,
        ))
    }

    pub async fn crawl_json(&self, params: CrawlParams) -> Result<Reply, Failure> {
        self.sweep_watch();

        let strategy = match params.strategy.as_deref() {
            None => ferret_fetch::crawl::Strategy::Bfs,
            Some(raw) => match ferret_fetch::crawl::Strategy::parse(raw) {
                Some(s) => s,
                None => {
                    return Err(Failure::invalid_params(format!(
                        "unknown strategy {raw:?}; expected bfs, dfs, sitemap, map or auto"
                    )));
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
        let mut output = result.output;
        // A page past the budget keeps its URL and title with an empty body: the caller
        // knows the page exists and can ask for it specifically.
        if let Some(max) = params.max_tokens_out {
            ferret_core::tokens::apply_aggregate_markdown_budget(
                &mut output.pages,
                |page| page.markdown.clone(),
                |page, body| page.markdown = body,
                max,
            );
        }
        let mut value =
            serde_json::to_value(&output).map_err(|e| Failure::internal(e.to_string()))?;
        if let Some(notice) = result.notice {
            value["notice"] = serde_json::Value::String(notice);
        }
        Ok(Reply::ok(value))
    }

    pub async fn diff_json(&self, params: DiffParams) -> Result<Reply, Failure> {
        self.sweep_watch();

        let granularity = match params.granularity.as_deref() {
            None => ferret_store::diff::Granularity::Line,
            Some(raw) => match ferret_store::diff::Granularity::parse(raw) {
                Some(g) => g,
                None => {
                    return Err(Failure::invalid_params(format!(
                        "unknown granularity {raw:?}; expected line or word"
                    )));
                }
            },
        };
        let shape = match params.output.as_deref() {
            None => ferret_store::diff::Shape::Unified,
            Some(raw) => match ferret_store::diff::Shape::parse(raw) {
                Some(s) => s,
                None => {
                    return Err(Failure::invalid_params(format!(
                        "unknown output {raw:?}; expected unified, hunks or summary"
                    )));
                }
            },
        };

        let mut notice = granularity.unimplemented();
        let (Some(old_side), Some(new_side)) = (params.old, params.new) else {
            return Err(Failure::invalid_params(
                "both old and new are required, each with markdown or url",
            ));
        };
        let old = match resolve_side(&self.fetcher, &old_side, "old") {
            Ok(text) => text,
            Err(message) => return Err(Failure::invalid_params(message)),
        };
        let new = match resolve_side(&self.fetcher, &new_side, "new") {
            Ok(text) => text,
            Err(message) => return Err(Failure::invalid_params(message)),
        };

        let diff = ferret_store::diff::compute_diff(shape, granularity, &old, &new);
        let mut value = serde_json::to_value(ferret_store::diff::to_output(&diff))
            .map_err(|e| Failure::internal(e.to_string()))?;
        if notice.is_none() && shape == ferret_store::diff::Shape::Hunks {
            notice = None;
        }
        if let Some(notice) = notice.take() {
            value["notice"] = serde_json::Value::String(notice.to_string());
        }
        Ok(Reply::ok(value))
    }

    pub async fn find_similar_json(&self, params: SimilarParams) -> Result<Reply, Failure> {
        self.sweep_watch();

        if params.url.is_none() && params.concept.is_none() {
            return Err(Failure::invalid_params(
                "either url or concept must be provided",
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
        let output = ferret_search::similar::run(
            &request,
            &self.search,
            self.fetcher.store(),
            self.fetcher.embedder(),
        )
        .await;
        Ok(Reply::ok(
            serde_json::to_value(&output).map_err(|e| Failure::internal(e.to_string()))?,
        ))
    }

    pub async fn cache_json(&self, params: CacheParams) -> Result<Reply, Failure> {
        self.sweep_watch();

        let mode = match params.mode.as_deref() {
            None => ferret_fetch::cache_tool::CacheMode::Fts,
            Some(raw) => match ferret_fetch::cache_tool::CacheMode::parse(raw) {
                Some(mode) => mode,
                None => {
                    return Err(Failure::invalid_params(format!(
                        "unknown mode {raw:?}; expected fts or hybrid"
                    )));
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
        Ok(Reply::ok(
            serde_json::to_value(&output).map_err(|e| Failure::internal(e.to_string()))?,
        ))
    }

    pub async fn watch_json(&self, params: WatchParams) -> Result<Reply, Failure> {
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
                Ok(Reply::ok(value))
            }
            Err(refusal) => Ok(Reply::error(serde_json::json!({
                "error": refusal.code,
                "error_reason": refusal.reason,
                "stage": refusal.stage,
                "hint": refusal.hint,
            }))),
        }
    }
}
