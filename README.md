# webferret

**Local-first web intelligence for AI agents — no keys, no cloud, no metered bill.**

webferret is a single Rust binary that gives humans and AI agents one surface for everything
web-related: search, fetch, crawl, extract, cache, find-similar, diff, and watch. It runs on your
machine, keeps its state in a local SQLite file, and speaks the same tool contract over a CLI, MCP
(stdio), a REST API, and MCP over HTTP (StreamableHTTP).

No account. No hosted backend. No per-call pricing.

### 中文简介

webferret 是给 AI agent 用的**一体化 web 工具**：搜索、抓取、爬取、结构化抽取、缓存检索、相似页查找、
文本 diff、页面变更监控——八个工具一套契约，同时提供 CLI、MCP（stdio 与 HTTP）和 REST 四种调用方式。

它完全跑在你自己机器上：页面、搜索结果、监控任务和配置只写入本地 SQLite（`~/.ferret`），默认不需要任何
API key，没有云端后端，也没有按次计费。唯一的可选下载是给 JavaScript 重页面用的 Chrome。它不向任何
远程服务上报数据——没有远端遥测，也没有"某个 webferret 服务"，因为它不存在。

## Why webferret

- **No API keys required.** The default engine pool works out of the box. Optional keys for Brave,
  GitHub, and Marginalia unlock additional engines; a keyless install is a complete install.
- **Local by default.** Pages, search answers, watch jobs, and settings live under `~/.ferret` in one
  SQLite database. Nothing is sent to a webferret service — there is no webferret service.
- **No metered bill.** Run it as often as you like. The only network traffic is the searches and
  pages you ask for.
- **One implementation, three surfaces.** The same eight tools are exposed as CLI subcommands, MCP
  tools for coding agents, and REST endpoints for anything else. The envelope, error codes, and
  caching rules are shared.
- **Pure Rust, easy to deploy.** One binary, SQLite compiled in, no Node or Python runtime. The only
  optional download is a managed Chrome for Testing build for JavaScript-heavy pages.
- **For humans and agents.** Tool subcommands emit one stable JSON document that a person can
  pipe through `jq` and an agent can parse directly. Operational commands (`status`, `health`,
  `doctor`, `verify`) print a readable report by default and a JSON document with `--json`.

## What it does

| Tool | What it does |
|---|---|
| `search` | Fans out across up to 22 engines in six verticals (general, news, code, docs, papers, images). Accepts one query or an array, merges results, reports per-engine telemetry, narrows by domain/date/phrase, can read the top result pages for verbatim evidence with citations, and can be rescored by an optional self-hosted reranking service. |
| `fetch` | Retrieves one URL as markdown with metadata and links, using an HTTP-first ladder with an optional TLS-impersonation rung and a browser tier only when the page needs it. Remembers which domains needed which rung. Reports which tier served the bytes; can return one heading's section, cut at a boundary, serve only the stored copy, read PDFs as text, and — in the browser tier — run click/type/scroll/upload/drag/download actions, take a full-page screenshot, use (and optionally write back) a configured session, and harden its fingerprint (`mode=stealth` or `FERRET_STEALTH`). |
| `crawl` | Walks one origin breadth- or depth-first, or seeds from its sitemaps, or maps URLs without bodies. Honours `robots.txt`, paces and overlaps requests, revalidates with ETags, and returns each page extracted. |
| `extract` | Reads one page as metadata, a CSS selector match, tables, a combined structured view (definitions, charts, key-value pairs, JSON-LD), brand identity, a known shape such as Article or Product, or the page's own site record (`mode: site`: GitHub, Stack Exchange, documentation, Reddit, YouTube, Amazon). |
| `cache` | Inspects, searches, clears, and change-checks the local store. SQLite with FTS5, plus token-budgeted reads, and an optional `mode=hybrid` vector leg. |
| `find-similar` | Fuses a local full-text pass with a live web search using reciprocal-rank fusion, plus a vector leg when an embedding service is configured and backfilled. |
| `diff` | Compares two texts or two cached pages and returns a unified diff, hunks, or a summary. Runs offline. |
| `watch` | Registers URLs with an interval and reports what changed. There is no background daemon: checks run when you ask, or when another tool call notices a job is overdue. |

Operational commands are included too: `ferret status`, `health`, `doctor`, and `verify` answer
questions about the install rather than the web, and `ferret tools` prints the full tool catalogue
with schemas.

### Offline mirrors

`ferret clone` turns a site into a script-free mirror, `ferret pack` collapses it into one ZIM, and
`ferret open` serves either one back:

```bash
ferret clone example.com --max-pages 50
ferret clone example.com --scroll --mobile --keep-noscript
ferret clone example.com --keep-overlays   # preserve consent/chat banners for archival fidelity
ferret clone example.com --hide-selector '.site-popup'   # add a site-specific overlay rule
ferret pack ~/.ferret/mirrors/example.com --out example.com.zim
ferret open example.com.zim
ferret pack ~/.ferret/mirrors/example.com --format binary --out example.com
ferret pack ~/.ferret/mirrors/example.com --index
ferret pack ~/.ferret/mirrors/example.com --incremental
```

A clone renders through the managed browser by default, or reads raw HTML with `--no-render` for a
static docs site. `--chrome`, `--headful`, `--control-url` and `--browser-pages` control the browser;
`--settle`, `--render-timeout` and `--scroll` control the page capture. Stale source encodings are
normalised to UTF-8, and `--mobile`/`--keep-noscript` improve legacy pages. Known consent/chat/newsletter
overlays are hidden before the snapshot and removed from the saved page; `--keep-overlays` turns that
off. The mirror lives under `$FERRET_DATA_DIR/mirrors/<host>/` unless `--out` says
otherwise. The ZIM is portable and readable by Kiwix-class readers; `ferret open` also accepts the
mirror directory directly. `--format binary` appends that ZIM to a copy of `ferret`, producing a single
executable that serves the site offline. `--index` adds a private Tantivy index; `ferret open` then
answers `/search?q=...` (Kiwix's own in-reader search is not claimed). This is a CLI-only surface for now — the eight MCP tools are unchanged.

## Use it as a human

```bash
ferret search "postgres logical replication" --max-results 5
ferret fetch https://example.com
ferret fetch https://github.com/rust-lang/rust/issues/1   # read in GitHub's own shape
ferret extract https://example.com --mode tables
ferret extract https://stackoverflow.com/questions/1 --mode site
ferret crawl https://example.com --max-depth 2 --max-pages 20
ferret cache ls --limit 10
ferret embed --limit 100
ferret warmup
ferret config --set learn_routing=false
ferret doctor --fix --dry-run
ferret watch add https://example.com --interval 3600
ferret diff --old "$OLD_TEXT" --new "$NEW_TEXT"
ferret fetch https://example.com --actions '[{"type":"click","selector":"#more"}]' --screenshot --screenshot-out shot.png
FERRET_AUTH_STATE_PATH=~/.ferret/state.json ferret fetch https://app.example.com --use-auth
```

Every tool subcommand writes exactly one JSON document to stdout (pipe it through `jq`); logs and
progress go to stderr. Exit codes are script-friendly: `0` success, `1` the tool ran and failed, `2`
the invocation was wrong. Operational commands print a human-readable report unless you pass
`--json`; on tool subcommands the flag is accepted for symmetry and changes nothing, because their
output is always the JSON document.

## Use it as an agent

**MCP over stdio** — point any MCP-capable client at `ferret mcp`:

```json
{
  "mcpServers": {
    "webferret": {
      "command": "/absolute/path/to/ferret",
      "args": ["mcp"]
    }
  }
}
```

The same eight tools are then available to the agent. `ferret doctor` detects and checks the config
files of Cursor, VS Code, Zed, Gemini CLI, Windsurf, OpenCode, and Codex, and reports what is missing.

**REST** — serve the tools over HTTP when stdio is not the right transport:

```bash
ferret serve --port 3333
# MCP over HTTP (StreamableHTTP) is at http://127.0.0.1:3333/mcp
curl http://127.0.0.1:3333/health
curl http://127.0.0.1:3333/v1/tools
curl -X POST http://127.0.0.1:3333/v1/search \
  -H 'content-type: application/json' \
  -d '{"query":"rust async runtime","max_results":5}'
```

`ferret serve` binds loopback by default and prints its base URL and OpenAPI path. Set
`FERRET_API_TOKEN` to require a bearer token; binding to a non-loopback address without a token is
refused unless you explicitly opt in.

## Getting started

### 1. Prerequisites

Rust 1.88 or newer. The repository pins its toolchain in `rust-toolchain.toml`; `rustup` will pick it
up automatically.

### 2. Build

```bash
git clone https://github.com/zeaphoo/webferret.git
cd webferret
cargo build --release
./target/release/ferret --help
```

Or install the binary into your Cargo bin directory:

```bash
cargo install --path crates/ferret-cli
```

### 3. Check the install

```bash
ferret doctor                       # every subsystem, and what would fix what is broken
ferret search "hello world" --max-results 3
ferret fetch https://example.com
```

State lives in `~/.ferret` by default; set `FERRET_DATA_DIR` to move it. `ferret config` prints the
effective configuration, and `$FERRET_DATA_DIR/config.toml` (plus `FERRET_*` environment variables)
can override it.

### 4. Optional: a semantic layer

The keyless install is keyword-only by design. To add a second opinion, point at a service you
already run:

```bash
export FERRET_EMBED_API_BASE=http://127.0.0.1:8081/v1   # OpenAI-compatible
export FERRET_EMBED_DIMENSIONS=1536                     # match your model's width
ferret embed --limit 100                                # fill the local vector table
ferret cache search "postgres replication" --mode hybrid
export FERRET_RERANK_API_BASE=http://127.0.0.1:8080/v1  # optional cross-encoder
```

With embeddings configured and backfilled, `find-similar` gains a vector leg, `cache mode=hybrid`
fuses text and vectors, and `FERRET_CONTEXT_RANK=1` adds a `context_cosine` pass to search. With no
service configured, all three stay keyword-only and report that in the payload.

### 5. Optional: route through a proxy

```bash
export FERRET_PROXY_URL=http://127.0.0.1:3128     # http(s) only; user:pass@ is accepted
export FERRET_NO_PROXY=example.com,.internal      # loopback always bypasses
```

The proxy covers the HTTP ladder, the TLS rung, engine sessions, the browser launch and the optional
model clients. `FERRET_USE_PROXY=0` keeps the URL but goes direct. Chrome cannot take proxy
credentials on the command line, so a proxy that requires auth will answer 407 in the browser tier.

### 6. Optional: install the browser tier

The HTTP ladder handles ordinary pages. For pages that require JavaScript, install the managed
browser once:

```bash
ferret browser install
```

Nothing is probed or installed behind your back: without this command, browser-dependent calls fail
fast with `browser_unavailable` instead of hanging on a download.

### 7. Connect an agent

Start with the MCP snippet above, or run `ferret serve` and use REST. `ferret doctor` will tell you
which detected clients are wired to the server.

## Testing

The regression corpus lives in `testdata/`:

- `testdata/snapshots/` — captured wire responses for all eight tools
- `testdata/fixtures/` — replay inputs used by the diff, crawl, and extract tests

Run the complete offline suite:

```bash
cargo test --workspace
```

This includes snapshot regression: every captured payload is deserialized through its Rust type,
re-serialized, and compared value-for-value and key-for-key, so a renamed or dropped field fails the
build. No network, browser, or model is needed.

The protocol rules and closed value sets are documented in [`docs/protocol.md`](docs/protocol.md).
Behaviour specifications for each subsystem live in [`docs/spec/`](docs/spec/).

## Licence

Apache-2.0. See [`LICENSE`](LICENSE).
