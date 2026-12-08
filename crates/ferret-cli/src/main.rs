//! The `ferret` binary: tool subcommands, plus the MCP stdio server.
//!
//! Two rules shape this file:
//!
//! 1. **stdout belongs to the caller.** A tool subcommand writes exactly one JSON
//!    document there; everything else — logs, progress, usage errors — goes to
//!    stderr. Under `ferret mcp` the same rule applies with the protocol as the
//!    owner of stdout.
//! 2. **Exit codes are part of the interface.** `0` success, `1` the tool ran and
//!    failed, `2` the invocation itself was wrong. A script must be able to branch
//!    without parsing output.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use ferret_clone::{AssetPolicy, BrowserPageSource, CloneConfig, Cloner, HttpPageSource, UrlMap};
use ferret_config::Config;
use ferret_core::surface::search_for_cli;
use ferret_fetch::browser::{BrowserManager, RenderOptions};
use ferret_fetch::{FetchRequest, Fetcher};
use ferret_http::HttpClient;
use ferret_mcp::WebferretServer;
use ferret_pack::{PackOptions, Target};
use ferret_search::{
    BING_SESSION_HEADERS, BING_WARMUP, BingEngine, DUCKDUCKGO_SESSION_HEADERS, DUCKDUCKGO_WARMUP,
    DuckDuckGoEngine, EngineClient, SearchRequest, SearchService, WikipediaEngine,
};

mod logging;

/// Exit code for "the tool ran and reported a failure".
const EXIT_TOOL_FAILURE: u8 = 1;
/// Exit code for "the invocation was wrong". clap uses 2 by default.
const EXIT_USAGE: u8 = 2;

#[derive(Parser, Debug)]
#[command(
    name = "ferret",
    version,
    about = "Local-first web intelligence for AI agents",
    long_about = None,
    disable_help_subcommand = true
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Serve MCP over stdio (for coding agents)
    Mcp,
    /// Search the web across public engines
    Search {
        /// One query, or several to hedge at once
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
        /// Maximum results
        #[arg(long, default_value_t = 10)]
        max_results: usize,
        /// Restrict to these engine names (comma separated)
        #[arg(long)]
        engines: Option<String>,
        /// Vertical hint: general, news, code, docs, papers, images
        #[arg(long)]
        category: Option<String>,
        /// Ask the engines again instead of serving a stored answer
        #[arg(long)]
        force_refresh: bool,
        /// Depth tier: ultra-fast (cache only), fast, balanced (default), deep
        #[arg(long)]
        search_depth: Option<String>,
        /// Keep only results on these hosts (comma separated)
        #[arg(long)]
        include_domains: Option<String>,
        /// Drop results on these hosts (comma separated)
        #[arg(long)]
        exclude_domains: Option<String>,
        /// Inclusive YYYY-MM-DD lower bound on publication date
        #[arg(long)]
        from_date: Option<String>,
        /// Inclusive YYYY-MM-DD upper bound on publication date
        #[arg(long)]
        to_date: Option<String>,
        /// Relative window: day, week, month or year
        #[arg(long)]
        time_range: Option<String>,
        /// Require the query's phrase in each result
        #[arg(long)]
        exact_match: bool,
        /// Read the top N result pages for evidence (0-3)
        #[arg(long)]
        read: Option<usize>,
        /// Cap the pages an implied read opens (default 3, max 20)
        #[arg(long)]
        max_fetches: Option<usize>,
        /// Attach each read page's markdown (implies reading)
        #[arg(long)]
        include_full_markdown: bool,
        /// Budget for page text, in cl100k tokens
        #[arg(long)]
        max_tokens_out: Option<usize>,
        /// Accepted for symmetry: tool commands always emit one JSON document
        #[arg(long)]
        json: bool,
    },
    /// Fetch one URL as markdown
    Fetch {
        /// Absolute URL
        url: String,
        /// Force browser rendering
        #[arg(long)]
        render_js: bool,
        /// default, cache (stored copy only) or stealth (static first, then a hardened browser)
        #[arg(long)]
        mode: Option<String>,
        /// Return only the section under this markdown heading
        #[arg(long)]
        section: Option<String>,
        /// Which matching section to take (default 0)
        #[arg(long, default_value_t = 0)]
        section_index: usize,
        /// Cut markdown at this many characters, preferring a paragraph boundary
        #[arg(long)]
        max_content_chars: Option<usize>,
        /// Truncate markdown to this many characters (hard slice)
        #[arg(long)]
        max_chars: Option<usize>,
        /// Budget for the returned markdown, in cl100k tokens
        #[arg(long)]
        max_tokens_out: Option<usize>,
        /// Read the page again instead of serving a stored capture
        #[arg(long)]
        force_refresh: bool,
        /// Browser actions as a JSON array, e.g.
        /// '[{"type":"click","selector":"#go"},{"type":"wait_for","selector":".row"}]'
        #[arg(long)]
        actions: Option<String>,
        /// Capture a full-page PNG and return it base64-encoded
        #[arg(long)]
        screenshot: bool,
        /// Write the requested screenshot's PNG bytes to this path
        #[arg(long, requires = "screenshot")]
        screenshot_out: Option<PathBuf>,
        /// Use the session from FERRET_AUTH_STATE_PATH or FERRET_CDP_URL
        #[arg(long)]
        use_auth: bool,
        /// Accepted for symmetry: tool commands always emit one JSON document
        #[arg(long)]
        json: bool,
    },
    /// Extract structured data from one page
    Extract {
        /// Absolute URL
        url: String,
        /// metadata, selector, tables, structured, brand, site, or schema with --named-schema
        #[arg(long, default_value = "metadata")]
        mode: String,
        /// CSS selector, required by --mode selector
        #[arg(long)]
        css_selector: Option<String>,
        /// Return every match of the selector
        #[arg(long)]
        multiple: bool,
        /// Known shape for --mode schema: Article, Recipe, Product, CodeSnippet, Paper,
        /// EventListing or JobPosting
        #[arg(long)]
        named_schema: Option<String>,
        /// Read the page again instead of using a stored capture
        #[arg(long)]
        force_refresh: bool,
        /// Budget for the extracted data, in cl100k tokens
        #[arg(long)]
        max_tokens_out: Option<usize>,
        /// Accepted for symmetry: tool commands always emit one JSON document
        #[arg(long)]
        json: bool,
    },
    /// Crawl one origin, bounded by depth and page count
    Crawl {
        /// Seed URL
        url: String,
        /// Link levels to follow
        #[arg(long, default_value_t = 2)]
        max_depth: usize,
        /// Maximum pages to read
        #[arg(long, default_value_t = 20)]
        max_pages: usize,
        /// bfs (default), dfs, sitemap, map (URLs only) or auto
        #[arg(long, default_value = "bfs")]
        strategy: String,
        /// Report link edges
        #[arg(long)]
        extract_links: bool,
        /// Read pages again instead of using stored captures
        #[arg(long)]
        force_refresh: bool,
        /// Aggregate budget for every page body, in cl100k tokens
        #[arg(long)]
        max_tokens_out: Option<usize>,
        /// Accepted for symmetry: tool commands always emit one JSON document
        #[arg(long)]
        json: bool,
    },
    /// Clone a site into a script-free mirror directory
    Clone {
        /// Seed URL, or a bare host (assumed HTTPS)
        url: String,
        /// Root directory; the mirror lands in <out>/<host>/
        #[arg(long)]
        out: Option<PathBuf>,
        /// Reserved directory for assets and crawl state
        #[arg(long)]
        reserved: Option<String>,
        /// Queue at most N page URLs (0 = unlimited)
        #[arg(long, default_value_t = 0)]
        max_pages: usize,
        /// Concurrent page renders
        #[arg(long)]
        workers: Option<usize>,
        /// Concurrent asset downloads
        #[arg(long)]
        asset_workers: Option<usize>,
        /// Link depth cap (0 = unlimited)
        #[arg(long, default_value_t = 0)]
        max_depth: usize,
        /// Skip assets larger than N MB (default: clone_max_asset_bytes)
        #[arg(long)]
        max_asset_mb: Option<u64>,
        /// Download bulk media, installers and PDFs instead of leaving them remote
        #[arg(long)]
        keep_media: bool,
        /// Extra asset extensions to leave remote, e.g. .svg
        #[arg(long = "skip-ext")]
        skip_ext: Vec<String>,
        /// Localise assets from any host, not just the seed's domain
        #[arg(long)]
        all_asset_hosts: bool,
        /// Per-request timeout in seconds
        #[arg(long, default_value_t = 30)]
        timeout: u64,
        /// Settle ceiling per page, in milliseconds
        #[arg(long)]
        settle: Option<u64>,
        /// Hard cap for one page render, in seconds
        #[arg(long)]
        render_timeout: Option<u64>,
        /// Scroll each page once to trigger lazy content
        #[arg(long)]
        scroll: bool,
        /// Unwrap noscript content instead of removing it
        #[arg(long)]
        keep_noscript: bool,
        /// Inject a viewport and readable-layout CSS for legacy sites
        #[arg(long)]
        mobile: bool,
        /// Keep known consent/chat/newsletter overlays instead of removing them
        #[arg(long)]
        keep_overlays: bool,
        /// Extra CSS selector to hide, e.g. ".newsletter" (repeatable)
        #[arg(long = "hide-selector")]
        hide_selector: Vec<String>,
        /// Keep at most N pages for reuse in the browser session
        #[arg(long)]
        browser_pages: Option<usize>,
        /// Use this Chromium-compatible binary instead of the managed browser
        #[arg(long)]
        chrome: Option<PathBuf>,
        /// Show the browser window instead of running headless
        #[arg(long)]
        headful: bool,
        /// Attach to an existing Chrome DevTools endpoint instead of launching
        #[arg(long)]
        control_url: Option<String>,
        /// Treat subdomains of the seed host as in scope
        #[arg(long)]
        subdomains: bool,
        /// Only crawl this path and its descendants
        #[arg(long)]
        scope_prefix: Option<String>,
        /// Path prefixes to skip, repeatable
        #[arg(long)]
        exclude: Vec<String>,
        /// Ignore robots.txt
        #[arg(long)]
        no_robots: bool,
        /// Override robots.txt Crawl-delay, in seconds
        #[arg(long)]
        crawl_delay: Option<f64>,
        /// Do not seed URLs from sitemaps
        #[arg(long)]
        no_sitemap: bool,
        /// Re-render pages in place
        #[arg(long)]
        refresh: bool,
        /// Delete the host's mirror before starting
        #[arg(long)]
        force: bool,
        /// Do not read or write resume state
        #[arg(long)]
        no_resume: bool,
        /// Read raw HTML over HTTP instead of rendering with a browser
        #[arg(long)]
        no_render: bool,
        /// Suppress the progress line
        #[arg(long)]
        quiet: bool,
    },
    /// Pack a clone into one ZIM archive
    Pack {
        /// Mirror directory, or a host name under the mirror root
        mirror: String,
        /// Output path (default <mirror-base>.zim, or <mirror-base> for binary)
        #[arg(long)]
        out: Option<PathBuf>,
        /// Output format: zim (default) or binary
        #[arg(long, default_value = "zim")]
        format: String,
        /// Base executable for --format binary (default this ferret)
        #[arg(long)]
        base: Option<PathBuf>,
        /// Reserved directory inside the mirror
        #[arg(long)]
        reserved: Option<String>,
        /// Archive title (default the main page's <title>, then the host name)
        #[arg(long)]
        title: Option<String>,
        /// Archive description
        #[arg(long)]
        description: Option<String>,
        /// Archive language code
        #[arg(long, default_value = "eng")]
        language: String,
        /// Archive date (YYYY-MM-DD); defaults to today
        #[arg(long)]
        date: Option<String>,
        /// Store every cluster raw, without zstd
        #[arg(long)]
        no_compress: bool,
        /// Build a private Tantivy search index for `ferret open`
        #[arg(long)]
        index: bool,
        /// Reuse compression from a `<out>.ferretcache` sidecar
        #[arg(long)]
        incremental: bool,
    },
    /// Serve a mirror directory or a .zim archive in a browser
    Open {
        /// A mirror directory or a .zim archive
        path: String,
        /// Address to listen on (default loopback and a free port)
        #[arg(long, default_value = "127.0.0.1:0")]
        addr: String,
        /// Reserved directory inside a mirror
        #[arg(long)]
        reserved: Option<String>,
        /// Do not launch a browser
        #[arg(long)]
        no_open: bool,
    },
    /// Compare two texts and report what changed
    Diff {
        /// The old text
        #[arg(long)]
        old: Option<String>,
        /// The new text
        #[arg(long)]
        new: Option<String>,
        /// Read the old side from a cached URL instead
        #[arg(long)]
        old_url: Option<String>,
        /// Read the new side from a cached URL instead
        #[arg(long)]
        new_url: Option<String>,
        /// unified (default), hunks or summary
        #[arg(long, default_value = "unified")]
        output: String,
        /// line (default) or word; section is not implemented
        #[arg(long, default_value = "line")]
        granularity: String,
        /// Accepted for symmetry: tool commands always emit one JSON document
        #[arg(long)]
        json: bool,
    },
    /// Find pages similar to a URL or a concept
    FindSimilar {
        /// A URL to find neighbours of, or a concept to search for
        target: String,
        /// Maximum results
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Search the local cache (default on)
        #[arg(long)]
        no_cache: bool,
        /// Search the web (default on)
        #[arg(long)]
        no_web: bool,
        /// Only these domains, comma separated
        #[arg(long)]
        domains: Option<String>,
        /// Accepted for symmetry: tool commands always emit one JSON document
        #[arg(long)]
        json: bool,
    },
    /// Embed cached pages that have no current vector
    Embed {
        /// How many pages to embed in this run
        #[arg(long, default_value_t = 100)]
        limit: usize,
        /// Re-embed pages whose stored vector is still current
        #[arg(long)]
        force: bool,
    },
    /// Print the tool catalogue and its derived schemas
    Tools {
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Print the effective configuration, or write one value into the config file
    Config {
        /// Write a key: --set learn_routing=false (repeatable)
        #[arg(long = "set", value_name = "KEY=VALUE")]
        set: Vec<String>,
        /// Remove a key from the config file (repeatable)
        #[arg(long = "unset", value_name = "KEY")]
        unset: Vec<String>,
    },
    /// Manage the browser engine used by `fetch`
    Browser {
        #[command(subcommand)]
        action: BrowserAction,
    },
    /// Watch URLs for changes: add, list, run, pause, resume, rm
    Watch {
        #[command(subcommand)]
        action: WatchAction,
    },
    /// Inspect and maintain the cache
    Cache {
        #[command(subcommand)]
        action: CacheAction,
    },
    /// Serve the tools over HTTP (REST; MCP stays on stdio)
    Serve {
        /// Port to bind. 0 picks a free one
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// Interface to bind
        #[arg(long)]
        host: Option<String>,
        /// Opt into open remote access when no token is configured
        #[arg(long)]
        allow_unauthenticated: bool,
    },
    /// What this install can do: subsystems, cache totals, client wiring
    Status {
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Ask a running `ferret serve` how it is
    Health {
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Check every subsystem and say what would fix what is broken
    Doctor {
        /// Carry out the fixes this build can run itself (currently: the browser install)
        #[arg(long)]
        fix: bool,
        /// With --fix, print what would run and change nothing
        #[arg(long)]
        dry_run: bool,
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Pay the one-time costs (store, HTTP client, browser launch) before the first request
    Warmup {
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// End-to-end smoke check: search, fetch, extract, synthesis, client wiring
    Verify {
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
enum WatchAction {
    /// Register a URL to watch
    Add {
        url: String,
        /// How often to check, in seconds (minimum 60)
        #[arg(long, default_value_t = 3600)]
        interval: i64,
        /// A CSS selector to scope the diff to (persisted; not applied yet)
        #[arg(long)]
        selector: Option<String>,
        /// `inline`, or a webhook URL that receives each change report
        #[arg(long)]
        notify: Option<String>,
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// List every watched URL, oldest first
    List {
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Run one job's check now
    Run {
        job_id: String,
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Stop a job from being checked
    Pause {
        job_id: String,
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Let a paused job be checked again
    Resume {
        job_id: String,
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Delete a job
    Rm {
        job_id: String,
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
enum CacheAction {
    /// Row counts, byte size and the captured time range
    Stats {
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Counts, schema version, on-disk size and whether the vector extension loaded
    Info {
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// List cached pages, newest first
    Ls {
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Print one cached page
    Get {
        url: String,
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Full-text search over cached pages
    Search {
        text: Option<String>,
        /// Only rows whose normalised URL matches this GLOB
        #[arg(long)]
        url_pattern: Option<String>,
        /// Only rows captured after this timestamp
        #[arg(long)]
        since: Option<String>,
        #[arg(long, default_value_t = 5)]
        limit: usize,
        /// An aggregate budget for the returned bodies, in cl100k tokens
        #[arg(long)]
        max_tokens_out: Option<usize>,
        /// `fts` (default) or `hybrid`; hybrid needs a configured embedding service and
        /// a filled vector table, and falls through to fts otherwise
        #[arg(long)]
        mode: Option<String>,
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Delete the rows a filter matches; refuses an empty filter
    Clear {
        #[arg(long)]
        query: Option<String>,
        #[arg(long)]
        url_pattern: Option<String>,
        #[arg(long)]
        since: Option<String>,
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Re-fetch the rows a filter matches and report what changed
    CheckChanges {
        #[arg(long)]
        query: Option<String>,
        #[arg(long)]
        url_pattern: Option<String>,
        #[arg(long)]
        since: Option<String>,
        #[arg(long, default_value_t = 100)]
        limit: usize,
        /// Emit one JSON document on stdout
        #[arg(long)]
        json: bool,
    },
    /// Remove one page from the cache
    Rm { url: String },
    /// Remove every page, or only the expired ones
    Purge {
        /// Only remove rows whose expiry has passed
        #[arg(long)]
        expired: bool,
    },
}

#[derive(Subcommand, Debug)]
enum BrowserAction {
    /// Download and install a managed Chrome for Testing build
    Install {
        /// Version to install; defaults to the pinned one
        #[arg(long)]
        version: Option<String>,
    },
    /// Show which browser would be used and where it lives
    List,
}

#[tokio::main]
async fn main() -> ExitCode {
    // A packed binary is the site, not the CLI. The trailer is checked before clap so every argument
    // is ignored, exactly as the packed artifact intends.
    if let Some(reader) = ferret_pack::embedded() {
        return match ferret_pack::open::run_embedded(reader, true).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("ferret: embedded viewer failed: {error}");
                ExitCode::from(EXIT_TOOL_FAILURE)
            }
        };
    }

    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            // clap already writes usage to stderr; the exit code is the contract.
            let _ = e.print();
            return ExitCode::from(EXIT_USAGE);
        }
    };

    match run(cli).await {
        Ok(code) => code,
        Err(e) => {
            // A setup failure (bad config, no client) is not a tool failure, but it
            // is not a usage error either. It goes to stderr with a plain code.
            eprintln!("ferret: {e}");
            ExitCode::from(EXIT_TOOL_FAILURE)
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    // `mcp` owns stdout, so logging must be configured for stderr before anything
    // else can print.
    let config = Config::load()?;
    logging::init(&config.log);

    match cli.command {
        Command::Mcp => {
            let server = build_server(&config)?;
            tracing::info!("serving MCP over stdio");
            server.serve_stdio().await?;
            Ok(ExitCode::SUCCESS)
        }

        Command::Search {
            query,
            max_results,
            engines,
            category,
            force_refresh,
            search_depth,
            include_domains,
            exclude_domains,
            from_date,
            to_date,
            time_range,
            exact_match,
            read,
            max_fetches,
            include_full_markdown,
            max_tokens_out,
            json: _,
        } => {
            let service = build_search(&config);
            let queries = ferret_search::fanout::normalize_queries(&query);
            if queries.is_empty() {
                eprintln!("ferret: query must contain at least one non-empty string");
                return Ok(ExitCode::from(EXIT_USAGE));
            }

            let depth = match search_depth.as_deref() {
                None => ferret_core::SearchDepth::default(),
                Some(raw) => match ferret_core::SearchDepth::parse(raw) {
                    Some(depth) => depth,
                    None => {
                        eprintln!(
                            "ferret: unknown --search-depth {raw:?}; expected ultra-fast, fast, \
                             balanced or deep"
                        );
                        return Ok(ExitCode::from(EXIT_USAGE));
                    }
                },
            };
            if let Some(n) = read
                && let Err(message) = ferret_fetch::page_read::validate_read(n)
            {
                eprintln!("ferret: {message}");
                return Ok(ExitCode::from(EXIT_USAGE));
            }
            if time_range.is_some() && (from_date.is_some() || to_date.is_some()) {
                eprintln!(
                    "ferret: --time-range cannot be combined with --from-date or --to-date; \
                     use one form"
                );
                return Ok(ExitCode::from(EXIT_USAGE));
            }
            for (field, value) in [("--from-date", &from_date), ("--to-date", &to_date)] {
                if let Some(value) = value
                    && !ferret_search::filters::is_valid_date(value)
                {
                    eprintln!("ferret: {field} must be YYYY-MM-DD; got {value:?}");
                    return Ok(ExitCode::from(EXIT_USAGE));
                }
            }

            let mut request = SearchRequest::over(queries);
            request.max_results = max_results;
            request.engines = engines.map(|e| split_list(&e));
            request.vertical = category.as_deref().and_then(parse_vertical);
            request.force_refresh = force_refresh;
            request.depth = depth;
            request.include_domains = include_domains
                .as_deref()
                .map(split_list)
                .unwrap_or_default();
            request.exclude_domains = exclude_domains
                .as_deref()
                .map(split_list)
                .unwrap_or_default();
            request.exact_match = exact_match;
            request.from_date = from_date.clone().or_else(|| {
                time_range
                    .as_deref()
                    .and_then(ferret_core::TimeRange::parse)
                    .map(ferret_search::filters::from_date_for_time_range)
            });
            if time_range.is_some() && request.from_date.is_none() {
                eprintln!(
                    "ferret: unknown --time-range {:?}; expected day, week, month or year",
                    time_range.unwrap_or_default()
                );
                return Ok(ExitCode::from(EXIT_USAGE));
            }
            request.to_date = to_date.clone();

            let mut output = service.search(request).await;

            let plan =
                ferret_fetch::page_read::plan(depth, read, include_full_markdown, max_fetches);
            if plan.read {
                let fetcher = Fetcher::from_config(&config)?;
                let query = output.query.clone();
                ferret_fetch::page_read::enrich(
                    &mut output,
                    &fetcher,
                    &query,
                    &ferret_fetch::page_read::ReadOptions {
                        plan,
                        include_full_markdown,
                        max_tokens_out,
                    },
                )
                .await;
            } else if (read.unwrap_or(0) > 0 || include_full_markdown) && !depth.reads_pages() {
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

            let failed = output.status == ferret_core::SearchStatus::Failed;

            // The CLI projection keeps `warning`; the MCP one renames it. Only one
            // shape exists here, so the flag selects formatting, not projection.
            let payload = search_for_cli(&output);
            print_json(&payload)?;

            Ok(if failed {
                ExitCode::from(EXIT_TOOL_FAILURE)
            } else {
                ExitCode::SUCCESS
            })
        }

        Command::Fetch {
            url,
            render_js,
            mode,
            section,
            section_index,
            max_content_chars,
            max_chars,
            max_tokens_out,
            force_refresh,
            actions,
            screenshot,
            screenshot_out,
            use_auth,
            json: _,
        } => {
            let mode = match mode.as_deref() {
                None => ferret_core::FetchMode::default(),
                Some(raw) => match ferret_core::FetchMode::parse(raw) {
                    Some(mode) => mode,
                    None => {
                        eprintln!(
                            "ferret: unknown --mode {raw:?}; expected cache, default or stealth"
                        );
                        return Ok(ExitCode::from(EXIT_USAGE));
                    }
                },
            };
            // An unknown action type is a usage error, not a silently dropped action.
            let actions: Vec<ferret_core::types::fetch::BrowserAction> = match actions {
                None => Vec::new(),
                Some(raw) => match serde_json::from_str(&raw) {
                    Ok(actions) => actions,
                    Err(error) => {
                        eprintln!("ferret: --actions is not a valid action array: {error}");
                        return Ok(ExitCode::from(EXIT_USAGE));
                    }
                },
            };
            if mode == ferret_core::FetchMode::Cache
                && (!actions.is_empty() || screenshot || use_auth)
            {
                eprintln!(
                    "ferret: --mode cache serves a stored copy: it cannot run --actions, take \
                     --screenshot, or use --use-auth"
                );
                return Ok(ExitCode::from(EXIT_USAGE));
            }
            let fetcher = Fetcher::from_config(&config)?;
            let outcome = if mode == ferret_core::FetchMode::Cache {
                fetcher.cache_only(&url)
            } else {
                fetcher
                    .fetch(
                        &url,
                        &FetchRequest {
                            render: render_js,
                            force_refresh,
                            headers: Vec::new(),
                            actions,
                            screenshot,
                            use_auth,
                            stealth: mode == ferret_core::FetchMode::Stealth,
                        },
                    )
                    .await
            };

            // `--screenshot-out` writes the bytes so a caller is not left decoding base64 by hand.
            // The payload keeps the base64: it is the wire shape, and this flag is a convenience.
            if let Some(path) = screenshot_out.as_deref() {
                match outcome.payload.screenshot.as_deref() {
                    Some(encoded) => match decode_png(encoded) {
                        Ok(bytes) => {
                            if let Err(error) = std::fs::write(path, bytes) {
                                eprintln!(
                                    "ferret: could not write the screenshot to {}: {error}",
                                    path.display()
                                );
                                return Ok(ExitCode::from(EXIT_TOOL_FAILURE));
                            }
                        }
                        Err(error) => {
                            eprintln!("ferret: the screenshot payload is not base64 PNG: {error}");
                            return Ok(ExitCode::from(EXIT_TOOL_FAILURE));
                        }
                    },
                    None => {
                        eprintln!(
                            "ferret: no screenshot was captured; the browser tier may have \
                             failed or the capture exceeded what the compositor allows"
                        );
                        return Ok(ExitCode::from(EXIT_TOOL_FAILURE));
                    }
                }
            }

            // The CLI failure shape IS the payload with `error` set — there is no
            // envelope here, which is exactly the divergence D-3 records.
            let ok = outcome.is_ok();
            let mut payload = outcome.payload;
            ferret_fetch::fetch_view::apply(
                &mut payload,
                &ferret_fetch::fetch_view::ViewOptions {
                    section,
                    section_index,
                    max_content_chars,
                },
            );
            if let Some(max) = max_chars {
                payload.markdown = payload.markdown.chars().take(max).collect();
            }
            if let Some(max) = max_tokens_out {
                payload.markdown = ferret_core::tokens::truncate_by_tokens(&payload.markdown, max);
            }
            if let Some(failure) = &payload.error {
                tracing::debug!(error = %failure, "fetch failed");
            }
            let mut value = serde_json::to_value(&payload)?;
            if let Some(failure) = &outcome.failure {
                // Mirror the code onto the payload the way the reference does: prose
                // in `error`, no `stage`.
                if let Some(obj) = value.as_object_mut() {
                    obj.insert(
                        "error".to_string(),
                        serde_json::Value::String(failure.reason.clone()),
                    );
                }
            }
            print_json(&value)?;

            Ok(if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(EXIT_TOOL_FAILURE)
            })
        }

        Command::Extract {
            url,
            mode,
            css_selector,
            multiple,
            named_schema,
            force_refresh,
            max_tokens_out,
            json: _,
        } => {
            let mode = match mode.as_str() {
                "metadata" => ferret_core::ExtractMode::Metadata,
                "selector" => ferret_core::ExtractMode::Selector,
                "tables" => ferret_core::ExtractMode::Tables,
                "schema" => ferret_core::ExtractMode::Schema,
                "structured" => ferret_core::ExtractMode::Structured,
                "brand" => ferret_core::ExtractMode::Brand,
                "site" => ferret_core::ExtractMode::Site,
                other => {
                    eprintln!(
                        "ferret: unknown mode {other:?}; expected metadata, selector, tables, \
                         structured, brand, site or schema"
                    );
                    return Ok(ExitCode::from(EXIT_USAGE));
                }
            };
            if let Some(name) = named_schema.as_deref() {
                if ferret_fetch::named_schema::canonical(name).is_none() {
                    eprintln!(
                        "ferret: unknown --named-schema {name:?}; valid values: {}",
                        ferret_fetch::named_schema::NAMES.join(", ")
                    );
                    return Ok(ExitCode::from(EXIT_USAGE));
                }
                if mode != ferret_core::ExtractMode::Schema {
                    eprintln!("ferret: --named-schema requires --mode schema");
                    return Ok(ExitCode::from(EXIT_USAGE));
                }
            }
            let request = ferret_fetch::extract_tool::ExtractRequest {
                url: url.clone(),
                mode,
                css_selector,
                multiple,
                named_schema,
            };
            let started = std::time::Instant::now();
            let fetcher = Fetcher::from_config(&config)?;
            let outcome = fetcher
                .fetch(
                    &url,
                    &FetchRequest {
                        render: false,
                        force_refresh,
                        headers: Vec::new(),

                        ..FetchRequest::default()
                    },
                )
                .await;
            if let Some(failure) = &outcome.failure {
                // The CLI failure shape is the payload with `error` set, not an envelope.
                let mut payload = outcome.payload.clone();
                payload.error = Some(failure.to_string());
                print_json(&serde_json::to_value(&payload)?)?;
                return Ok(ExitCode::from(EXIT_TOOL_FAILURE));
            }
            let html = outcome
                .raw_html
                .clone()
                .unwrap_or_else(|| outcome.payload.markdown.clone());
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let (extracted, notice) = ferret_fetch::extract_tool::run(&request, &html);
            let mut payload = ferret_fetch::extract_tool::output_for(
                &request,
                extracted,
                elapsed_ms,
                &outcome.payload.url,
            );
            if let Some(max) = max_tokens_out
                && ferret_fetch::extract_tool::apply_budget(&mut payload.data, max)
            {
                payload.truncated = Some(true);
                payload.warnings = Some(vec![format!(
                    "output trimmed to fit max_tokens_out: {max} tokens"
                )]);
            }
            let mut value = serde_json::to_value(&payload)?;
            if let Some(notice) = notice {
                value["notice"] = serde_json::Value::String(notice);
            }
            print_json(&value)?;
            Ok(ExitCode::SUCCESS)
        }

        Command::Crawl {
            url,
            max_depth,
            max_pages,
            strategy,
            extract_links,
            force_refresh,
            max_tokens_out,
            json: _,
        } => {
            let Some(strategy) = ferret_fetch::crawl::Strategy::parse(&strategy) else {
                eprintln!(
                    "ferret: unknown strategy {strategy:?}; expected bfs, dfs, sitemap, map or auto"
                );
                return Ok(ExitCode::from(EXIT_USAGE));
            };
            let mut request = ferret_fetch::crawl::CrawlRequest::new(url);
            request.max_depth = max_depth;
            request.max_pages = max_pages;
            request.strategy = strategy;
            request.extract_links = extract_links;
            request.force_refresh = force_refresh;

            let fetcher = Fetcher::from_config(&config)?;
            let result = ferret_fetch::crawl::run(&fetcher, &request).await;
            let mut output = result.output;
            if let Some(max) = max_tokens_out {
                ferret_core::tokens::apply_aggregate_markdown_budget(
                    &mut output.pages,
                    |page| page.markdown.clone(),
                    |page, body| page.markdown = body,
                    max,
                );
            }
            let mut value = serde_json::to_value(&output)?;
            if let Some(notice) = result.notice {
                value["notice"] = serde_json::Value::String(notice);
            }
            print_json(&value)?;
            Ok(ExitCode::SUCCESS)
        }

        Command::Clone {
            url,
            out,
            reserved,
            max_pages,
            workers,
            asset_workers,
            max_depth,
            max_asset_mb,
            keep_media,
            skip_ext,
            all_asset_hosts,
            timeout,
            settle,
            render_timeout,
            scroll,
            keep_noscript,
            mobile,
            keep_overlays,
            hide_selector,
            browser_pages,
            chrome,
            headful,
            control_url,
            subdomains,
            scope_prefix,
            exclude,
            no_robots,
            crawl_delay,
            no_sitemap,
            refresh,
            force,
            no_resume,
            no_render,
            quiet,
        } => {
            let seed = UrlMap::parse_seed(&url).map_err(|error| anyhow::anyhow!(error))?;
            let out_dir = out.unwrap_or_else(|| config.mirror_dir.clone());
            let mut clone_config = CloneConfig::new(out_dir);
            clone_config.reserved = reserved.unwrap_or_else(|| config.clone_reserved.clone());
            clone_config.scope = ferret_clone::Scope {
                include_subdomains: subdomains,
                prefix: scope_prefix,
                exclude,
            };
            clone_config.max_pages = max_pages;
            clone_config.page_workers = workers.unwrap_or(config.clone_page_workers).max(1);
            clone_config.asset_workers = asset_workers.unwrap_or(config.clone_asset_workers).max(1);
            clone_config.max_depth = max_depth;
            clone_config.crawl_delay = crawl_delay
                .filter(|seconds| *seconds > 0.0)
                .map(std::time::Duration::from_secs_f64);
            clone_config.respect_robots = !no_robots;
            clone_config.follow_sitemap = !no_sitemap;
            clone_config.resume = !no_resume;
            clone_config.persist = !no_resume;
            clone_config.refresh = refresh;
            clone_config.force = force;
            clone_config.keep_noscript = keep_noscript;
            clone_config.mobile_readable = mobile;
            clone_config.remove_overlays = !keep_overlays;
            clone_config.hide_selectors = hide_selector.clone();
            clone_config.asset_policy = AssetPolicy {
                same_domain_only: !all_asset_hosts,
                skip_bulk: !keep_media,
                skip_extensions: skip_ext
                    .into_iter()
                    .map(|extension| {
                        let extension = extension.trim().to_ascii_lowercase();
                        if extension.starts_with('.') {
                            extension
                        } else {
                            format!(".{extension}")
                        }
                    })
                    .collect(),
                max_bytes: max_asset_mb
                    .map(|mb| mb.saturating_mul(1024 * 1024))
                    .unwrap_or(config.clone_max_asset_bytes),
            };

            let mut http_config = config.clone();
            http_config.http_timeout_ms = timeout.saturating_mul(1000).max(1);
            let http = HttpClient::new(&http_config)?;
            let overlay_css = if keep_overlays {
                None
            } else {
                Some(ferret_clone::consent::css(&hide_selector))
            };
            let source: std::sync::Arc<dyn ferret_clone::PageSource> = if no_render {
                std::sync::Arc::new(HttpPageSource::new(http.clone()))
            } else {
                let manager = BrowserManager::new(&config).with_chrome(chrome);
                let browser = BrowserPageSource::with_launch(
                    manager,
                    RenderOptions {
                        timeout: std::time::Duration::from_secs(
                            render_timeout.unwrap_or(30).max(1),
                        ),
                        settle: std::time::Duration::from_millis(
                            settle.unwrap_or(config.browser_settle_ms),
                        ),
                        scroll,
                        allow_downloads: false,
                        stealth: false,
                        overlay_css,
                    },
                    !headful,
                    browser_pages
                        .unwrap_or(ferret_fetch::browser::PAGE_POOL_LIMIT)
                        .max(1),
                    control_url,
                );
                if !browser.available() {
                    eprintln!(
                        "ferret: browser_unavailable: no managed browser is installed; run \
                         `ferret browser install` or pass --no-render"
                    );
                    return Ok(ExitCode::from(EXIT_TOOL_FAILURE));
                }
                std::sync::Arc::new(browser)
            };
            let cloner = Cloner::new(seed, clone_config, source, http);
            let mirror = cloner.mirror().to_path_buf();
            let cancel = cloner.cancel_token();
            let cancel_for_signal = std::sync::Arc::clone(&cancel);
            let signal = tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    cancel_for_signal.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            });
            if !quiet {
                eprintln!("ferret clone {}", mirror.display());
            }
            let result = cloner.run().await.map_err(|error| anyhow::anyhow!(error))?;
            signal.abort();
            if cancel.load(std::sync::atomic::Ordering::Relaxed) && !quiet {
                eprintln!("interrupted; resume state saved (rerun to continue)");
            }
            if !quiet {
                eprintln!(
                    "done {}  pages {} (paths {})  assets {}  skipped {}  errors {}",
                    result.mirror.display(),
                    result.stats.pages,
                    result.stats.page_paths,
                    result.stats.assets,
                    result.stats.assets_skipped,
                    result.stats.page_errors + result.stats.asset_errors
                );
                if result.stats.pages > result.stats.page_paths {
                    eprintln!(
                        "  query variants {}",
                        result.stats.pages - result.stats.page_paths
                    );
                }
                if result.stats.pages_linked > 0 {
                    eprintln!("  linked duplicates {}", result.stats.pages_linked);
                }
                if result.stats.overlays_removed > 0 {
                    eprintln!("  overlays removed {}", result.stats.overlays_removed);
                }
                for failure in &result.stats.failures {
                    eprintln!("  {} {}: {}", failure.kind, failure.url, failure.reason);
                }
                eprintln!("  open ferret open {}", result.mirror.display());
            }
            Ok(ExitCode::SUCCESS)
        }

        Command::Pack {
            mirror,
            out,
            format,
            base,
            reserved,
            title,
            description,
            language,
            date,
            no_compress,
            index,
            incremental,
        } => {
            let mirror = ferret_pack::resolve_mirror(&mirror, &config.mirror_dir)
                .map_err(|error| anyhow::anyhow!(error))?;
            let date = date.unwrap_or_else(|| time::OffsetDateTime::now_utc().date().to_string());
            let options = PackOptions {
                out,
                no_compress,
                title,
                description,
                language,
                date,
                scraper_version: format!("ferret {}", env!("CARGO_PKG_VERSION")),
                reserved: reserved.unwrap_or_else(|| config.clone_reserved.clone()),
                index,
                incremental,
                cache_path: None,
            };
            match format.as_str() {
                "zim" => {
                    let outcome = ferret_pack::pack(&mirror, &options)
                        .map_err(|error| anyhow::anyhow!(error))?;
                    eprintln!(
                        "ferret pack {}  ({} entries, {} bytes)",
                        outcome.path.display(),
                        outcome.stats.entries,
                        outcome.stats.bytes
                    );
                    eprintln!("  open ferret open {}", outcome.path.display());
                }
                "binary" => {
                    let (zim, stats) = ferret_pack::pack_bytes(&mirror, &options)
                        .map_err(|error| anyhow::anyhow!(error))?;
                    let out = options.out.clone().unwrap_or_else(|| {
                        mirror
                            .file_name()
                            .map(PathBuf::from)
                            .unwrap_or_else(|| PathBuf::from("site"))
                    });
                    let windows = base
                        .as_deref()
                        .map(ferret_pack::binary::is_pe_image)
                        .unwrap_or(cfg!(windows));
                    let out = if windows {
                        ferret_pack::binary::with_exe_suffix(out)
                    } else {
                        out
                    };
                    let binary_options = ferret_pack::BinaryOptions {
                        out: out.clone(),
                        base,
                    };
                    let bytes = ferret_pack::build_binary(&zim, &binary_options)
                        .map_err(|error| anyhow::anyhow!(error))?;
                    eprintln!(
                        "ferret pack {}  ({} entries, {} bytes)",
                        out.display(),
                        stats.entries,
                        bytes
                    );
                    eprintln!("  run {}", out.display());
                }
                other => {
                    eprintln!("ferret: unknown --format {other:?}; expected zim or binary");
                    return Ok(ExitCode::from(EXIT_USAGE));
                }
            }
            Ok(ExitCode::SUCCESS)
        }

        Command::Open {
            path,
            addr,
            reserved,
            no_open,
        } => {
            let target = Target::classify(&path).map_err(|error| anyhow::anyhow!(error))?;
            let address = ferret_pack::serve::parse_addr(&addr)?;
            let reserved = reserved.unwrap_or_else(|| config.clone_reserved.clone());
            ferret_pack::open::run(target, address, !no_open, &reserved)
                .await
                .map_err(|error| anyhow::anyhow!(error))?;
            Ok(ExitCode::SUCCESS)
        }

        Command::Diff {
            old,
            new,
            old_url,
            new_url,
            output,
            granularity,
            json: _,
        } => {
            let Some(shape) = ferret_store::diff::Shape::parse(&output) else {
                eprintln!("ferret: unknown output {output:?}; expected unified, hunks or summary");
                return Ok(ExitCode::from(EXIT_USAGE));
            };
            let Some(granularity) = ferret_store::diff::Granularity::parse(&granularity) else {
                eprintln!("ferret: unknown granularity {granularity:?}; expected line or word");
                return Ok(ExitCode::from(EXIT_USAGE));
            };
            let resolve = |inline: Option<String>,
                           url: Option<String>,
                           label: &str|
             -> anyhow::Result<String> {
                if let Some(text) = inline {
                    return Ok(text);
                }
                let Some(url) = url else {
                    anyhow::bail!("{label} is required, as --{label} text or --{label}-url");
                };
                let store = ferret_store::Store::open_with(&config.cache_path(), ttl(&config))?;
                match store.get_content(&url)? {
                    Some(row) => Ok(row.markdown.unwrap_or_default()),
                    None => anyhow::bail!(
                        "no cached content for {url}; run `ferret fetch` or `ferret crawl` first"
                    ),
                }
            };
            let old_text = resolve(old, old_url, "old")?;
            let new_text = resolve(new, new_url, "new")?;
            let computed =
                ferret_store::diff::compute_diff(shape, granularity, &old_text, &new_text);
            let mut value = serde_json::to_value(ferret_store::diff::to_output(&computed))?;
            if let Some(notice) = granularity.unimplemented() {
                value["notice"] = serde_json::Value::String(notice.to_string());
            }
            print_json(&value)?;
            Ok(ExitCode::SUCCESS)
        }

        Command::FindSimilar {
            target,
            limit,
            no_cache,
            no_web,
            domains,
            json: _,
        } => {
            let target = target.trim().to_string();
            if target.is_empty() {
                eprintln!("ferret: a url or a concept is required");
                return Ok(ExitCode::from(EXIT_USAGE));
            }
            let mut request = ferret_search::similar::SimilarRequest {
                url: None,
                concept: None,
                max_results: limit.clamp(1, 50),
                include_cache: !no_cache,
                include_web: !no_web,
                include_domains: domains
                    .map(|d| {
                        d.split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                exclude_domains: Vec::new(),
            };
            // A URL target is a seed; anything else is a concept.
            if url::Url::parse(&target).is_ok() {
                request.url = Some(target);
            } else {
                request.concept = Some(target);
            }

            let service = build_search(&config);
            let store = if config.cache_enabled {
                ferret_store::Store::open_with(&config.cache_path(), ttl(&config)).ok()
            } else {
                None
            };
            let embedder = ferret_embed::EmbeddingClient::from_config(&config);
            let output =
                ferret_search::similar::run(&request, &service, store.as_ref(), embedder.as_ref())
                    .await;
            print_json(&serde_json::to_value(&output)?)?;
            Ok(ExitCode::SUCCESS)
        }

        Command::Embed { limit, force } => {
            let Some(client) = ferret_embed::EmbeddingClient::from_config(&config) else {
                eprintln!(
                    "ferret: no embedding endpoint configured; set FERRET_EMBED_API_BASE to an \
                     OpenAI-compatible base URL (and FERRET_EMBED_DIMENSIONS to the model's width)"
                );
                return Ok(ExitCode::from(EXIT_USAGE));
            };
            if !config.cache_enabled {
                eprintln!(
                    "ferret: the cache is disabled, so there are no pages to embed; \
                     set FERRET_CACHE_ENABLED=1 to open it"
                );
                return Ok(ExitCode::from(EXIT_USAGE));
            }
            let store = ferret_store::Store::open_with(&config.cache_path(), ttl(&config))?;
            let report = ferret_embed::backfill(&store, &client, limit, force).await;
            print_json(&serde_json::to_value(&report)?)?;
            Ok(if report.failed > 0 {
                ExitCode::from(EXIT_TOOL_FAILURE)
            } else {
                ExitCode::SUCCESS
            })
        }

        Command::Cache { action } => run_cache(&config, action).await,

        Command::Serve {
            port,
            host,
            allow_unauthenticated,
        } => {
            let host = host.unwrap_or_else(|| config.daemon_host.clone());
            let allow = allow_unauthenticated
                || std::env::var("FERRET_SERVE_ALLOW_UNAUTHENTICATED").as_deref() == Ok("1");
            let token = ferret_serve::resolve_token(
                std::env::var("FERRET_API_TOKEN").ok().as_deref(),
                std::env::var("FERRET_API_TOKEN_FILE").ok().as_deref(),
            );
            // The bind gate runs before the socket opens: a daemon that discovers it is exposed by
            // reading an advisory is a daemon that was exposed.
            let token = match ferret_serve::evaluate_bind_gate(&host, token, allow) {
                ferret_serve::BindGate::Allowed { token } => token,
                ferret_serve::BindGate::Refused { message } => {
                    eprintln!("ferret: {message}");
                    return Ok(ExitCode::from(EXIT_USAGE));
                }
            };
            let auth = ferret_serve::AuthContext {
                token,
                bind_is_loopback: ferret_serve::is_loopback_bind(&host),
                allow_unauthenticated: allow,
                bind_host: host.clone(),
            };
            let fetcher = std::sync::Arc::new(Fetcher::from_config(&config)?);
            let search = std::sync::Arc::new(build_search(&config));
            let server = std::sync::Arc::new(ferret_mcp::WebferretServer::new(
                search,
                std::sync::Arc::clone(&fetcher),
            ));
            let health = ferret_serve::HealthSource::for_config(&config);
            let serving = ferret_serve::serve(&host, port, server, auth.clone(), health)
                .await
                .map_err(|e| anyhow::anyhow!("cannot bind {host}:{port}: {e}"))?;
            // Prose on stderr; stdout belongs to a protocol, not to a log.
            for line in ferret_serve::router::serve_startup_lines(serving.base_url(), &auth) {
                eprintln!("[ferret serve] {line}");
            }
            tokio::signal::ctrl_c().await?;
            eprintln!("[ferret serve] shutting down");
            drop(serving);
            Ok(ExitCode::SUCCESS)
        }

        Command::Status { json } => {
            let bag = ferret_ops::status(&config);
            if json {
                print_json(&serde_json::to_value(&bag)?)?;
            } else {
                // stderr: stdout is the machine channel, and a status that interleaved prose with
                // JSON would break the one caller that pipes it.
                eprint!("{}", ferret_ops::format_status(&bag));
            }
            Ok(ExitCode::SUCCESS)
        }

        Command::Health { json } => {
            let base = format!("http://{}:{}", config.daemon_host, config.daemon_port);
            match ferret_ops::probe_daemon(&base).await {
                Ok(report) => {
                    if json {
                        print_json(&serde_json::to_value(&report)?)?;
                    } else {
                        eprintln!("Status: {}", report.status);
                        eprintln!("Search engine: {}", report.searxng);
                        eprintln!("Browsers: {}", report.browsers);
                        eprintln!("Cache: {}", report.cache);
                        eprintln!("Uptime: {}s", report.uptime_seconds);
                    }
                    let code = if report.status == "healthy" {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::from(1)
                    };
                    Ok(code)
                }
                Err(failure) => {
                    if json {
                        print_json(&serde_json::to_value(&failure)?)?;
                    } else {
                        eprintln!("Daemon is not running at {base}");
                        eprintln!(
                            "`ferret serve` is not implemented in this build — `ferret mcp` \
                                   speaks the same protocol over stdio"
                        );
                    }
                    Ok(ExitCode::from(1))
                }
            }
        }

        Command::Doctor { fix, dry_run, json } => {
            let report = ferret_ops::doctor(&config);
            let mut applied = Vec::new();
            if fix || dry_run {
                applied = apply_fixes(&config, &report.fixes, dry_run).await?;
            }
            if json {
                let mut value = serde_json::to_value(&report)?;
                if fix || dry_run {
                    value["applied"] = serde_json::to_value(&applied)?;
                }
                print_json(&value)?;
            } else {
                for check in &report.checks {
                    let mark = match check.status {
                        ferret_ops::doctor::Status::Ok => "✓",
                        ferret_ops::doctor::Status::Failed => "✗",
                        ferret_ops::doctor::Status::Skipped => "⊘",
                    };
                    eprintln!("{mark} {}: {}", check.name, check.detail);
                }
                for fix in &report.fixes {
                    eprintln!("  fix {}: {}", fix.check, fix.command);
                }
                for entry in &applied {
                    let verb = if entry.ran { "ran" } else { "would run" };
                    let outcome = if entry.ok { "ok" } else { "failed" };
                    eprintln!("  {verb} {}: {outcome} — {}", entry.check, entry.detail);
                }
            }
            // A fix that was requested and failed is a failed run, even when the probe list is
            // unchanged: the caller asked for a repair, not for a report.
            let failed_fix = applied.iter().any(|entry| entry.ran && !entry.ok);
            let code = if failed_fix {
                1
            } else {
                report.exit_code as u8
            };
            Ok(ExitCode::from(code))
        }

        Command::Warmup { json } => {
            let report = ferret_ops::warmup(&config).await;
            if json {
                print_json(&serde_json::to_value(&report)?)?;
            } else {
                for check in &report.checks {
                    let mark = match check.status {
                        "ok" => "✓",
                        "failed" => "✗",
                        _ => "⊘",
                    };
                    eprintln!(
                        "{mark} {} ({} ms): {}",
                        check.name, check.elapsed_ms, check.detail
                    );
                }
                eprintln!("warmup finished in {} ms", report.elapsed_ms);
            }
            Ok(ExitCode::from(u8::from(!report.ok)))
        }

        Command::Verify { json } => {
            let fetcher = Fetcher::from_config(&config)?;
            let search = build_search(&config);
            let report = ferret_ops::verify(&search, &fetcher, &ferret_ops::home_dir()).await;
            if json {
                print_json(&serde_json::to_value(&report)?)?;
            } else {
                for capability in &report.capabilities {
                    eprintln!(
                        "{:>7}  {}: {}",
                        capability.status, capability.capability, capability.detail
                    );
                }
            }
            Ok(ExitCode::from(if report.all_passed { 0 } else { 1 }))
        }
        Command::Watch { action } => run_watch(&config, action).await,

        Command::Tools { json } => {
            let catalogue = ferret_mcp::tool_catalogue();
            if json {
                print_json(&serde_json::to_value(&catalogue)?)?;
            } else {
                for tool in catalogue {
                    println!("{}\n  {}", tool.name, tool.description);
                }
            }
            Ok(ExitCode::SUCCESS)
        }

        Command::Config { set, unset } => {
            if set.is_empty() && unset.is_empty() {
                print_json(&serde_json::to_value(&config)?)?;
                return Ok(ExitCode::SUCCESS);
            }
            let mut sets = Vec::with_capacity(set.len());
            for entry in &set {
                let Some((key, value)) = entry.split_once('=') else {
                    eprintln!("ferret: --set expects KEY=VALUE, got {entry:?}");
                    return Ok(ExitCode::from(EXIT_USAGE));
                };
                if key.trim().is_empty() {
                    eprintln!("ferret: --set needs a key before the '='");
                    return Ok(ExitCode::from(EXIT_USAGE));
                }
                sets.push((key.trim().to_string(), value.to_string()));
            }
            let env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
            let path = ferret_config::config_file_path(&env);
            let outcome = ferret_config::edit::edit(&path, &sets, &unset, &env)?;
            print_json(&serde_json::json!({
                "path": outcome.path,
                "written": outcome.written,
                "changed": outcome.changed,
                "notes": outcome.notes,
            }))?;
            Ok(ExitCode::SUCCESS)
        }

        Command::Browser { action } => match action {
            BrowserAction::Install { version } => {
                let fetcher = Fetcher::from_config(&config)?;
                let manager = fetcher.browser();
                // Progress goes to stderr: a browser install can run underneath an
                // MCP session, where stdout belongs to the protocol.
                let installed = manager
                    .install(&ferret_http::HttpClient::new(&config)?, version.as_deref())
                    .await?;
                print_json(&serde_json::json!({
                    "ok": true,
                    "version": installed.version,
                    "executable": installed.executable,
                    "bytes": installed.bytes,
                    "reused": installed.reused,
                }))?;
                Ok(ExitCode::SUCCESS)
            }
            BrowserAction::List => {
                let fetcher = Fetcher::from_config(&config)?;
                let manager = fetcher.browser();
                let resolved = manager.resolve();
                let available = manager.installed();
                print_json(&serde_json::json!({
                    "pinned_version": manager.pinned_version(),
                    "root": manager.root(),
                    "resolved": resolved.as_ref().map(|s| s.describe()),
                    "resolved_executable": resolved.as_ref().map(|s| s.executable()),
                    "managed": available.as_ref().map(|s| s.describe()),
                }))?;
                Ok(if resolved.is_some() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(EXIT_TOOL_FAILURE)
                })
            }
        },
    }
}

fn arc<E: ferret_search::Engine + 'static>(engine: E) -> std::sync::Arc<dyn ferret_search::Engine> {
    std::sync::Arc::new(engine)
}

fn build_search(config: &Config) -> SearchService {
    let http = ferret_http::HttpClient::new(config).expect("an HTTP client should always build");
    let timeout = std::time::Duration::from_millis(config.engine_timeout_ms);

    // A session per engine: its own cookie jar and warm-up. A failure to build one
    // is not fatal — the engine runs on the plain client and reports a degraded
    // transport, which is how a soft block gets traced to its cause.
    //
    // The headers go on the SESSION, not on each query, because the warm-up visit
    // needs them too: without `Accept-Language` there the origin infers a market from
    // the IP and keeps it in a cookie that the query's own header cannot override.
    let session = |engine: &'static str,
                   warmup: &'static str,
                   headers: &'static [(&'static str, &'static str)]| {
        match ferret_tls::Session::from_config(config, engine, Some(warmup), headers.to_vec()) {
            Ok(s) => Some(s),
            Err(e) => {
                tracing::warn!(engine, error = %e, "could not build a browser-shaped session");
                None
            }
        }
    };

    // Every adapter this build has, placed by name. Which ones run for a given query is
    // the vertical's decision (`ferret_search::verticals`), not this function's: the same
    // engine carries a different weight in different pools, so the choice has to be made
    // per request.
    let adapters: Vec<(&'static str, std::sync::Arc<dyn ferret_search::Engine>)> = vec![
        // General.
        (
            "bing",
            arc(BingEngine::new(
                EngineClient::new(
                    "bing",
                    http.clone(),
                    session("bing", BING_WARMUP, BING_SESSION_HEADERS),
                ),
                timeout,
            )),
        ),
        (
            "duckduckgo",
            arc(DuckDuckGoEngine::new(
                EngineClient::new(
                    "duckduckgo",
                    http.clone(),
                    session("duckduckgo", DUCKDUCKGO_WARMUP, DUCKDUCKGO_SESSION_HEADERS),
                ),
                timeout,
            )),
        ),
        // No session: Wikimedia's own user-agent policy makes impersonation a needless
        // lie, and the endpoint has no anti-bot layer to get past.
        (
            "wikipedia",
            arc(WikipediaEngine::new(EngineClient::new(
                "wikipedia",
                http.clone(),
                None,
            ))),
        ),
        // News.
        (
            "hn-algolia",
            arc(ferret_search::engines::feeds::HnAlgoliaEngine::new(
                EngineClient::new("hn-algolia", http.clone(), None),
                timeout,
            )),
        ),
        (
            "lobsters",
            arc(ferret_search::engines::feeds::LobstersEngine::new(
                EngineClient::new("lobsters", http.clone(), None),
                timeout,
            )),
        ),
        (
            "bing_news",
            arc(ferret_search::engines::bing_news::BingNewsEngine::new(
                EngineClient::new(
                    "bing_news",
                    http.clone(),
                    session(
                        "bing_news",
                        ferret_search::engines::bing_news::WARMUP,
                        ferret_search::engines::bing_news::SESSION_HEADERS,
                    ),
                ),
                timeout,
            )),
        ),
        // Code.
        (
            "stackoverflow",
            arc(ferret_search::engines::code::StackOverflowEngine::new(
                EngineClient::new("stackoverflow", http.clone(), None),
                timeout,
            )),
        ),
        (
            "devdocs",
            arc(ferret_search::engines::code::DevDocsEngine::new()),
        ),
        (
            "crates-io",
            arc(ferret_search::engines::crates_io::CratesIoEngine::new(
                EngineClient::new("crates-io", http.clone(), None),
                timeout,
                config.user_agent.clone(),
            )),
        ),
        // Docs and code both.
        (
            "mdn",
            arc(ferret_search::engines::refs::MdnEngine::new(
                EngineClient::new("mdn", http.clone(), None),
                timeout,
            )),
        ),
        // Long-tail web indexes: opt-in, each with its own index, so they add an
        // independent signal when a caller names them.
        (
            "mojeek",
            arc(ferret_search::engines::longtail::MojeekEngine::new(
                EngineClient::new("mojeek", http.clone(), None),
                timeout,
            )),
        ),
        (
            "marginalia",
            arc(ferret_search::engines::longtail::MarginaliaEngine::new(
                EngineClient::new("marginalia", http.clone(), None),
                timeout,
                config.marginalia_api_key.clone(),
            )),
        ),
        (
            "mwmbl",
            arc(ferret_search::engines::longtail::MwmblEngine::new(
                EngineClient::new("mwmbl", http.clone(), None),
                timeout,
            )),
        ),
        // Images. `ddg-image` is deliberately on the plain client: a browser-shaped
        // session gets a 202 challenge from `i.js` while a plain request answers.
        (
            "ddg-image",
            arc(ferret_search::engines::images::DdgImageEngine::new(
                EngineClient::new("ddg-image", http.clone(), None),
                timeout,
            )),
        ),
        // Papers.
        (
            "arxiv",
            arc(ferret_search::engines::papers::ArxivEngine::new(
                EngineClient::new("arxiv", http.clone(), None),
                timeout,
            )),
        ),
        (
            "semantic-scholar",
            arc(ferret_search::engines::papers::SemanticScholarEngine::new(
                EngineClient::new("semantic-scholar", http.clone(), None),
                timeout,
            )),
        ),
        (
            "openalex",
            arc(ferret_search::engines::papers::OpenAlexEngine::new(
                EngineClient::new("openalex", http.clone(), None),
                timeout,
            )),
        ),
        (
            "dblp",
            arc(ferret_search::engines::papers::DblpEngine::new(
                EngineClient::new("dblp", http.clone(), None),
                timeout,
            )),
        ),
        (
            "openreview",
            arc(ferret_search::engines::papers::OpenReviewEngine::new(
                EngineClient::new("openreview", http.clone(), None),
                timeout,
            )),
        ),
    ];

    // Key-gated engines exist only when their credential does, which is why they are
    // appended here rather than declared in a pool that would dispatch them regardless.
    let mut adapters = adapters;
    if let Some(key) = config.brave_api_key.clone() {
        adapters.push((
            "brave",
            arc(ferret_search::engines::longtail::BraveEngine::new(
                EngineClient::new("brave", http.clone(), None),
                timeout,
                key.clone(),
            )),
        ));
        adapters.push((
            "brave-image",
            arc(ferret_search::engines::images::BraveImageEngine::new(
                EngineClient::new("brave-image", http.clone(), None),
                timeout,
                key,
            )),
        ));
    }

    SearchService::from_pools(adapters, config)
}

fn build_server(config: &Config) -> anyhow::Result<WebferretServer> {
    let fetcher = Fetcher::from_config(config)?;
    Ok(WebferretServer::new(
        Arc::new(build_search(config)),
        Arc::new(fetcher),
    ))
}

/// Write exactly one JSON document to stdout.
/// Decode the base64 PNG a screenshot field carries.
fn decode_png(encoded: &str) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| error.to_string())
}

fn print_json(value: &serde_json::Value) -> anyhow::Result<()> {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, value)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}

/// Split a comma-separated CLI list, lowercasing and dropping empties.
fn split_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_vertical(raw: &str) -> Option<ferret_core::Vertical> {
    use ferret_core::Vertical::*;
    Some(match raw.to_ascii_lowercase().as_str() {
        "general" => General,
        "news" => News,
        "code" => Code,
        "docs" => Docs,
        "papers" => Papers,
        "images" => Images,
        _ => return None,
    })
}

/// `ferret watch …`
///
/// The reference's CLI verbs map onto the tool's actions, and every mutation carries the same
/// caveat: a one-shot process has no resident scheduler, so a job created here does not fire on
/// its own. Saying so is better than a write that looks like it did something it did not.
/// One attempted fix, for the report.
#[derive(Debug, Clone, serde::Serialize)]
struct AppliedFix {
    check: String,
    command: String,
    /// False for a dry run: the command was planned, not executed.
    ran: bool,
    ok: bool,
    detail: String,
}

/// Run the fixes `doctor` asked for, where this build has an operation behind them.
///
/// The set is closed (`FixAction`), not the report's `command` string: a diagnostic is data, and
/// executing its text through a shell would make every report a potential command injection.
async fn apply_fixes(
    config: &Config,
    fixes: &[ferret_ops::Fix],
    dry_run: bool,
) -> anyhow::Result<Vec<AppliedFix>> {
    let mut applied = Vec::new();
    for fix in fixes {
        let Some(action) = fix.action else {
            applied.push(AppliedFix {
                check: fix.check.clone(),
                command: fix.command.clone(),
                ran: false,
                ok: false,
                detail: "no operation in this build; run the command yourself".to_string(),
            });
            continue;
        };
        if dry_run {
            applied.push(AppliedFix {
                check: fix.check.clone(),
                command: fix.command.clone(),
                ran: false,
                ok: true,
                detail: "dry run: nothing was changed".to_string(),
            });
            continue;
        }
        match action {
            ferret_ops::FixAction::InstallBrowser => {
                let fetcher = Fetcher::from_config(config)?;
                let manager = fetcher.browser();
                match manager
                    .install(&ferret_http::HttpClient::new(config)?, None)
                    .await
                {
                    Ok(installed) => applied.push(AppliedFix {
                        check: fix.check.clone(),
                        command: fix.command.clone(),
                        ran: true,
                        ok: true,
                        detail: format!(
                            "installed {} at {}",
                            installed.version,
                            installed.executable.display()
                        ),
                    }),
                    Err(error) => applied.push(AppliedFix {
                        check: fix.check.clone(),
                        command: fix.command.clone(),
                        ran: true,
                        ok: false,
                        detail: error.to_string(),
                    }),
                }
            }
        }
    }
    Ok(applied)
}

async fn run_watch(config: &Config, action: WatchAction) -> anyhow::Result<ExitCode> {
    if !config.cache_enabled {
        eprintln!(
            "ferret: the cache is disabled (FERRET_CACHE_ENABLED=0); a watch job is a row in \
             that database, so there is nowhere to put it"
        );
        return Ok(ExitCode::from(EXIT_TOOL_FAILURE));
    }
    let fetcher = Fetcher::from_config(config)?;

    let (request, json) = match action {
        WatchAction::Add {
            url,
            interval,
            selector,
            notify,
            json,
        } => (
            ferret_fetch::watch::WatchRequest {
                action: Some("create".to_string()),
                url: Some(url),
                interval_seconds: Some(interval),
                selector,
                notification: notify,
                ..Default::default()
            },
            json,
        ),
        WatchAction::List { json } => (
            ferret_fetch::watch::WatchRequest {
                action: Some("list".to_string()),
                ..Default::default()
            },
            json,
        ),
        WatchAction::Run { job_id, json } => (
            ferret_fetch::watch::WatchRequest {
                action: Some("check".to_string()),
                job_id: Some(job_id),
                ..Default::default()
            },
            json,
        ),
        WatchAction::Pause { job_id, json } => (
            ferret_fetch::watch::WatchRequest {
                action: Some("pause".to_string()),
                job_id: Some(job_id),
                ..Default::default()
            },
            json,
        ),
        WatchAction::Resume { job_id, json } => (
            ferret_fetch::watch::WatchRequest {
                action: Some("resume".to_string()),
                job_id: Some(job_id),
                ..Default::default()
            },
            json,
        ),
        WatchAction::Rm { job_id, json } => (
            ferret_fetch::watch::WatchRequest {
                action: Some("delete".to_string()),
                job_id: Some(job_id),
                ..Default::default()
            },
            json,
        ),
    };

    let mutation = matches!(
        request.action.as_deref(),
        Some("create" | "delete" | "pause" | "resume")
    );

    match ferret_fetch::watch::run(&request, &fetcher).await {
        Ok(outcome) => {
            let mut value = ferret_mcp::watch_outcome_json(&outcome);
            if mutation {
                value["notice"] =
                    serde_json::Value::String(ferret_fetch::watch::scheduler_caveat().into());
            }
            if json {
                print_json(&value)?;
            } else if let Some(changes) = &outcome.changes_since_last {
                for change in changes {
                    let what = match (&change.error, change.changed) {
                        (Some(error), _) => format!("error: {error}"),
                        (None, true) => change
                            .diff_summary
                            .clone()
                            .unwrap_or_else(|| "changed".to_string()),
                        (None, false) => "unchanged".to_string(),
                    };
                    println!(
                        "{:<9}  {}  {}",
                        if change.changed { "changed" } else { "same" },
                        change.url,
                        what
                    );
                }
            } else if outcome.jobs.is_empty() {
                println!("(no watched URLs)");
            } else {
                for job in &outcome.jobs {
                    println!(
                        "{:<8}  every {:<5}s  {:<19}  {}",
                        job.status.as_str(),
                        job.interval_seconds,
                        job.last_check_at
                            .map(ferret_store::timestamp::format_ms)
                            .unwrap_or_else(|| "never".to_string()),
                        job.url
                    );
                }
            }
            if mutation && !json {
                eprintln!("note: {}", ferret_fetch::watch::scheduler_caveat());
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(refusal) => {
            if json {
                print_json(&serde_json::json!({
                    "jobs": [],
                    "error": refusal.reason,
                }))?;
            }
            eprintln!("ferret: {}", refusal.reason);
            if let Some(hint) = &refusal.hint {
                eprintln!("  {hint}");
            }
            Ok(ExitCode::from(EXIT_TOOL_FAILURE))
        }
    }
}

/// `ferret cache …`
///
/// An inspector, not the `cache` MCP tool: it answers "why was this not served from
/// the cache", which is a question about a row, a TTL and a timestamp.
async fn run_cache(config: &Config, action: CacheAction) -> anyhow::Result<ExitCode> {
    if !config.cache_enabled {
        eprintln!(
            "ferret: the cache is disabled (FERRET_CACHE_ENABLED=0); nothing is stored and \
             this command has nothing to inspect"
        );
        return Ok(ExitCode::from(EXIT_TOOL_FAILURE));
    }
    let store = ferret_store::Store::open_with(&config.cache_path(), ttl(config))?;
    // The tool needs a fetcher: `check_changes` re-fetches, and the other verbs read the same
    // store through it so both surfaces answer from one place.
    let fetcher = Fetcher::from_config(config)?;

    match action {
        CacheAction::Stats { json } => {
            let output = ferret_fetch::cache_tool::run(
                &ferret_fetch::cache_tool::CacheRequest {
                    stats: true,
                    ..Default::default()
                },
                &fetcher,
            )
            .await;
            if let Some(error) = &output.error {
                if json {
                    print_json(&serde_json::to_value(&output)?)?;
                }
                eprintln!("ferret: {error}");
                return Ok(ExitCode::from(EXIT_TOOL_FAILURE));
            }
            let stats = output.stats.clone().expect("stats requested");
            if json {
                print_json(&serde_json::to_value(&output)?)?;
            } else {
                println!("pages       {}", stats.total_urls);
                println!("size        {} MB", stats.total_size_mb);
                println!(
                    "captures    {} .. {}",
                    if stats.oldest.is_empty() {
                        "-"
                    } else {
                        &stats.oldest
                    },
                    if stats.newest.is_empty() {
                        "-"
                    } else {
                        &stats.newest
                    }
                );
            }
            Ok(ExitCode::SUCCESS)
        }

        CacheAction::Info { json } => {
            let stats = store.stats()?;
            let (answers, expired) = store.answer_counts()?;
            if json {
                print_json(&serde_json::json!({
                    "path": store.path(),
                    "pages": stats.pages,
                    "answers": answers,
                    "expired_answers": expired,
                    "migrations": stats.migrations,
                    "oldest_capture": stats.oldest_capture,
                    "newest_capture": stats.newest_capture,
                    "bytes": stats.bytes,
                    "vector_search": stats.vec_extension,
                    "enabled": config.cache_enabled,
                }))?;
            } else {
                println!("path        {}", store.path());
                println!("pages       {}", stats.pages);
                println!("answers     {} ({} expired)", answers, expired);
                println!(
                    "captures    {} .. {}",
                    stats.oldest_capture.as_deref().unwrap_or("-"),
                    stats.newest_capture.as_deref().unwrap_or("-")
                );
                println!("size        {} bytes", stats.bytes);
                println!("migrations  {} applied", stats.migrations);
                if !stats.vec_extension {
                    println!("vectors     unavailable: this build does not load sqlite-vec");
                }
            }
            Ok(ExitCode::SUCCESS)
        }

        CacheAction::Ls { limit, json } => {
            let rows = store.list_content(limit)?;
            if json {
                print_json(&serde_json::to_value(
                    rows.iter().map(row_json).collect::<Vec<_>>(),
                )?)?;
            } else if rows.is_empty() {
                println!("(nothing cached)");
            } else {
                for row in &rows {
                    println!(
                        "{:<19}  {:<8}  {}",
                        row.fetched_at,
                        row.fetch_method.as_deref().unwrap_or("-"),
                        row.url
                    );
                }
            }
            Ok(ExitCode::SUCCESS)
        }

        CacheAction::Get { url, json } => match store.get_content(&url)? {
            Some(row) => {
                if json {
                    print_json(&row_json(&row))?;
                } else {
                    println!("url         {}", row.url);
                    println!("normalized  {}", row.normalized_url);
                    println!("title       {}", row.title.as_deref().unwrap_or("-"));
                    println!("fetched     {}", row.fetched_at);
                    println!(
                        "expires     {}",
                        row.expires_at.as_deref().unwrap_or("never")
                    );
                    println!(
                        "method      {}  status {}",
                        row.fetch_method.as_deref().unwrap_or("-"),
                        row.http_status
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| "-".into())
                    );
                    println!("hash        {}", row.content_hash.as_deref().unwrap_or("-"));
                    println!("---");
                    println!("{}", row.markdown.as_deref().unwrap_or(""));
                }
                Ok(ExitCode::SUCCESS)
            }
            None => {
                eprintln!("ferret: nothing cached for {url}");
                Ok(ExitCode::from(EXIT_TOOL_FAILURE))
            }
        },

        CacheAction::Search {
            text,
            url_pattern,
            since,
            limit,
            max_tokens_out,
            mode,
            json,
        } => {
            let Some(mode) = mode
                .as_deref()
                .map(ferret_fetch::cache_tool::CacheMode::parse)
                .unwrap_or(Some(ferret_fetch::cache_tool::CacheMode::Fts))
            else {
                eprintln!("ferret: unknown mode {mode:?}; expected fts or hybrid");
                return Ok(ExitCode::from(EXIT_USAGE));
            };
            let request = ferret_fetch::cache_tool::CacheRequest {
                query: text.clone(),
                url_pattern,
                since,
                mode,
                limit: Some(limit),
                max_tokens_out,
                ..Default::default()
            };
            let output = ferret_fetch::cache_tool::run(&request, &fetcher).await;
            if let Some(error) = &output.error {
                eprintln!("ferret: {error}");
                return Ok(ExitCode::from(EXIT_TOOL_FAILURE));
            }
            if output.error.is_some() && json {
                print_json(&serde_json::to_value(&output)?)?;
            }
            let results = output.results.clone().unwrap_or_default();
            if json {
                print_json(&serde_json::to_value(&output)?)?;
            } else if results.is_empty() {
                println!("(no cached page matches)");
            } else {
                for row in &results {
                    println!("{:<19}  {}\n    {}", row.fetched_at, row.url, row.title);
                }
            }
            Ok(ExitCode::SUCCESS)
        }

        CacheAction::Clear {
            query,
            url_pattern,
            since,
            json,
        } => {
            let request = ferret_fetch::cache_tool::CacheRequest {
                query,
                url_pattern,
                since,
                clear: true,
                ..Default::default()
            };
            let output = ferret_fetch::cache_tool::run(&request, &fetcher).await;
            if let Some(error) = &output.error {
                if json {
                    print_json(&serde_json::to_value(&output)?)?;
                }
                eprintln!("ferret: {error}");
                return Ok(ExitCode::from(EXIT_USAGE));
            }
            if json {
                print_json(&serde_json::to_value(&output)?)?;
            } else {
                println!("removed {} row(s)", output.cleared.unwrap_or(0));
            }
            Ok(ExitCode::SUCCESS)
        }

        CacheAction::CheckChanges {
            query,
            url_pattern,
            since,
            limit,
            json,
        } => {
            let request = ferret_fetch::cache_tool::CacheRequest {
                query,
                url_pattern,
                since,
                check_changes: true,
                limit: Some(limit),
                ..Default::default()
            };
            let output = ferret_fetch::cache_tool::run(&request, &fetcher).await;
            if let Some(error) = &output.error {
                eprintln!("ferret: {error}");
                return Ok(ExitCode::from(EXIT_TOOL_FAILURE));
            }
            let changes = output.changes.clone().unwrap_or_default();
            if json {
                print_json(&serde_json::to_value(&output)?)?;
            } else if changes.is_empty() {
                println!("(nothing cached matches)");
            } else {
                for change in &changes {
                    let what = match (&change.error, change.changed) {
                        (Some(error), _) => format!("error: {error}"),
                        (None, true) => change
                            .diff_summary
                            .clone()
                            .unwrap_or_else(|| "changed".to_string()),
                        (None, false) => "unchanged".to_string(),
                    };
                    println!(
                        "{:<8}  {}  {}",
                        if change.changed { "changed" } else { "same" },
                        change.url,
                        what
                    );
                }
            }
            Ok(ExitCode::SUCCESS)
        }

        CacheAction::Rm { url } => {
            let removed = store.delete_content(&url)?;
            println!("removed {removed} row(s)");
            Ok(if removed == 0 {
                ExitCode::from(EXIT_TOOL_FAILURE)
            } else {
                ExitCode::SUCCESS
            })
        }

        CacheAction::Purge { expired } => {
            let removed = if expired {
                store.purge_expired_content()? + store.delete_all_answers()?
            } else {
                store.delete_all_content()? + store.delete_all_answers()?
            };
            println!("removed {removed} row(s)");
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn ttl(config: &Config) -> ferret_store::Ttl {
    ferret_store::Ttl {
        content_seconds: config.cache_ttl_content,
        search_seconds: config.cache_ttl_search,
    }
}

fn row_json(row: &ferret_store::CachedContent) -> serde_json::Value {
    serde_json::json!({
        "url": row.url,
        "normalized_url": row.normalized_url,
        "title": row.title,
        "fetched_at": row.fetched_at,
        "expires_at": row.expires_at,
        "fetch_method": row.fetch_method,
        "http_status": row.http_status,
        "content_hash": row.content_hash,
        "completeness": row.completeness.level,
        "chars": row.markdown.as_deref().map(str::chars).map(Iterator::count).unwrap_or(0),
    })
}

#[cfg(test)]
mod pool_tests {
    use super::*;

    /// Every engine a pool names must exist in this build.
    ///
    /// This is a real failure that happened while writing the change: `bing_news` was
    /// added to the news pool before its adapter was wired, so `pool_for` skipped it and
    /// the news vertical silently dispatched three engines instead of four. Nothing
    /// failed — the reference's own telemetry is what revealed it. Hence a test.
    #[test]
    fn every_pooled_engine_has_an_adapter() {
        let config = Config::default();
        let service = build_search(&config);
        let built: Vec<&str> = service.engine_names();
        for vertical in [
            ferret_core::Vertical::General,
            ferret_core::Vertical::News,
            ferret_core::Vertical::Code,
            ferret_core::Vertical::Docs,
            ferret_core::Vertical::Papers,
        ] {
            for entry in ferret_search::verticals::pool(vertical)
                .iter()
                .chain(ferret_search::verticals::keyed_for(vertical, |_| false).iter())
            {
                assert!(
                    built.contains(&entry.name),
                    "{} names {:?}, which has no adapter in this build",
                    match vertical {
                        ferret_core::Vertical::General => "general",
                        ferret_core::Vertical::News => "news",
                        ferret_core::Vertical::Code => "code",
                        ferret_core::Vertical::Docs => "docs",
                        ferret_core::Vertical::Papers => "papers",
                        ferret_core::Vertical::Images => "images",
                    },
                    entry.name
                );
            }
        }
    }

    /// The name in the pool is the name the reference reports, and it is not always the
    /// file name: `bing-news.ts` reports `bing_news`.
    #[test]
    fn the_news_pool_reports_the_reference_names() {
        let names: Vec<&str> = ferret_search::verticals::pool(ferret_core::Vertical::News)
            .iter()
            .filter(|e| !e.opt_in)
            .map(|e| e.name)
            .collect();
        assert_eq!(
            names,
            vec!["hn-algolia", "lobsters", "bing_news", "duckduckgo"]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verticals_parse_case_insensitively() {
        assert_eq!(parse_vertical("DOCS"), Some(ferret_core::Vertical::Docs));
        assert_eq!(
            parse_vertical("papers"),
            Some(ferret_core::Vertical::Papers)
        );
    }

    #[test]
    fn an_unknown_vertical_is_none_rather_than_a_guess() {
        assert_eq!(parse_vertical("sports"), None);
    }
}
