# Wire protocol

webferret exposes one tool contract over three transports. The Rust types in
`crates/ferret-core/src/types/` are authoritative; this document describes the rules that apply to
all of them and the shapes a client can rely on.

## Transports

| Surface | Entry point | Request | Response |
|---|---|---|---|
| CLI | `ferret <tool>` | flags and arguments | one JSON document on stdout |
| MCP | `ferret mcp` (stdio) | MCP tool call | MCP tool result |
| REST | `ferret serve` | `POST /v1/<tool>` with a JSON body | JSON payload, or an error envelope |

- **CLI stdout is the payload channel.** Logs and progress go to stderr. Exit codes are `0`
  success, `1` the tool ran and failed, `2` the invocation was wrong.
- **REST** binds `127.0.0.1:3333` by default. `GET /health`, `GET /v1/tools`, and
  `GET /openapi.json` are discovery routes. Set `FERRET_API_TOKEN` to require
  `Authorization: Bearer <token>`; a non-loopback bind without a token is refused unless
  explicitly opted into.
- **MCP** exposes the eight tool names `search`, `fetch`, `extract`, `crawl`, `diff`,
  `find_similar`, `cache`, and `watch`. Request schemas are served by `ferret tools --json`,
  `GET /v1/tools`, and the OpenAPI document.

## Envelope rules

1. **A successful call returns the tool payload object.** There is no extra wrapper around it.
2. **Optional fields are absent when not applicable, not `null`.** Conditional fields are
   `Option<T>` plus `skip_serializing_if = "Option::is_none"`.
3. **Nullable-but-required fields are present with `null`.** Examples: a search's
   `query_understanding.date_hint`, a fetch's `solve_method` when a challenge blocked the page.
   `Option<Option<T>>` cannot express this distinction, so these use a tri-state field.
4. **Enums are snake_case strings.** An unknown value is a deserialization error rather than a
   silent fallback.
5. **Numbers accept either JSON integers or floats.** A field typed `f64` must accept `1` as well
   as `0.83`.
6. **Array order is preserved** where the specification defines it (results, warnings, hunks,
   crawl pages).
7. **Cached answers are marked.** `cached: true` and `cached_at` mean the payload was served from
   the local store; `--force-refresh` bypasses the cache.
8. **Machine failures and page failures are different.** A page that cannot be read may settle a
   cache entry; a missing browser engine or an unavailable subsystem must not.

## Errors

MCP and REST use the stage envelope:

```json
{
  "ok": false,
  "error": "invalid_url",
  "error_reason": "The URL is not absolute",
  "stage": "fetch",
  "hint": "Pass an absolute http(s) URL"
}
```

`error` is a stable machine code, `stage` names the tool, and `hint` is optional. REST also sets
an HTTP status. The CLI instead returns the tool's own payload with a prose `error` field, because
that is the wire shape the CLI contract uses; scripts branch on the exit code.

A `search` whose `status` is `failed` is a failed REST call; `partial` and `empty` are successful
calls with a degraded payload.

## Tools

| Tool | What a caller gets |
|---|---|
| `search` | `status`, `reason`, `results[]` with score components, `engine_telemetry[]`, `engine_warnings[]`, `query_understanding`; plus `evidence[]` and `citations[]` when the call read result pages. Accepts one query or an array. |
| `fetch` | `url`, `title`, `markdown`, `metadata`, `links`, `images`, `fetch_method`, `cached`, `content_completeness`, and failure fields when the page could not be read. `metadata.section_matched` is present when the call asked for a section; a PDF's markdown is its extracted text. `action_results[]` is present when the request carried `actions`, and `screenshot` when it asked for one. `extractor` names the pass that produced `markdown` — absent for the generic readability pass, `site:<name>` when a site extractor did. |
| `extract` | `mode` plus `data`: metadata, one selector match (or several), tables, a structured object, a brand object, a site record (`mode: site`), or a named shape (`mode: schema` + `named_schema`). A caller-supplied JSON Schema is refused by name. A `max_tokens_out` cut sets `truncated` and names what was cut in `warnings`. |
| `crawl` | `pages[]` with each page's extracted content, plus the bounded traversal result. `strategy: map` returns `urls[]` and no pages; `sitemap_found` reports whether a sitemap contributed seeds. |
| `diff` | A unified diff, hunks, or a summary. Pure function of its two inputs; no network. |
| `find_similar` | `results[]` fused from the local full-text index, a web search and — when configured and backfilled — a vector leg, with `method` and `embedding_available` reporting which legs could answer. |
| `cache` | Stats, page listings, full-text search, clear, and change checks over the local store. |
| `watch` | `job` or `jobs[]` with status, interval, last check, and any change report. |

### Interaction knobs

| knob | values | default |
|---|---|---|
| `actions` | ordered list of `{type: click\|type\|wait\|wait_for\|scroll\|screenshot, …}` | none |
| `screenshot` | capture a full-page PNG into `screenshot` (base64) | `false` |
| `use_auth` | run inside `FERRET_AUTH_STATE_PATH` or `FERRET_CDP_URL` | `false` |
| `actions[type: upload]` | `{selector, files[]}` — set a file input's files | — |
| `actions[type: drag]` | `{from, to}` — dispatch an HTML5 drag | — |
| `actions[type: download]` | `{selector}` — click and return the file as `{filename, bytes, base64}` | — |

Any of the three forces the browser rung and bypasses a cached read. `mode=cache` refuses all three
by name: a stored copy cannot be clicked, captured, or read through a session. An authenticated read
is never written to the cache.

`FERRET_FETCH_TLS=off|auto|on` enables the TLS-impersonation rung (`fetch_method: tls-impersonation`):
`auto` tries it when plain HTTP is blocked or fails at the connection level, `on` starts there.
`FERRET_ROUTING` (default on) remembers which domains needed the browser or the impersonating client
and starts there next time, for a week.

`mode: stealth` reads statically first and escalates into a fingerprint-hardened browser when the body
is thin or a challenge shell. `FERRET_STEALTH` (`off`/`auto`/`on`) decides when an ordinary browser
fetch hardens: `auto` (default) only after a challenge blocked the lower tiers, `on` always.
`FERRET_STEALTH_TIMEZONE` sets the timezone the page claims.

### Reading, filters and depth

`search` accepts a small set of request-only knobs. None of them adds a required response field.

| knob | values | default |
|---|---|---|
| `search_depth` | `ultra-fast` (answer cache only), `fast` (engines only), `balanced`, `deep` (reads result pages) | `balanced` |
| `read` | `0`..`3` result pages to read for evidence | unset |
| `max_fetches` | cap on an implied read, at most 20 | 3 |
| `include_full_markdown` | attach `results[].markdown_content`; implies reading | `false` |
| `max_tokens_out` | budget for page text (evidence excerpts and full markdown) | evidence: 4000 |
| `include_domains` / `exclude_domains` | host allow/deny; an exclude wins | none |
| `exact_match` | require the query's phrase in title or snippet | `false` |
| `from_date` / `to_date` | inclusive `YYYY-MM-DD` publication bounds; an undated result passes | none |
| `time_range` | `day`, `week`, `month`, `year`; resolves to `from_date`; cannot be combined with it | none |

Reranking is configuration, not a request field: with `FERRET_RERANK_API_BASE` set, a configured
service rescoring the fused list fills `results[].evidence_score.components.cross_encoder` and can
drop results below `FERRET_RELEVANCE_THRESHOLD`; with it unset, `cross_encoder` stays absent.

Embeddings are configuration too: `FERRET_EMBED_API_BASE` enables `find-similar`'s vector leg,
`cache mode=hybrid` and — with `FERRET_CONTEXT_RANK=1` — a semantic pass that fills
`results[].evidence_score.components.context_cosine` and rescales `relevance_score` within
`[0.8, 1.2]`. With no service configured, `context_cosine` is `0.0` and the vector leg is absent.
See `docs/spec/embeddings.md`.

`fetch`, `crawl` and `extract` accept `max_tokens_out`: for `fetch` it bounds the returned markdown,
for `crawl` it is spent across page bodies in order (a page past the budget keeps its URL and title
with an empty body), and for `extract` it drops trailing rows or matches. Only `extract` reports the
cut on the wire, through `truncated` and `warnings`.

### Field presence

The snapshots under `testdata/snapshots/` are the observed corpus. The contract rule is:

- a field present in **100%** of captured parent instances is required;
- a field present in less than 100% is **conditional** and absent when it has no value;
- `results[].markdown_content` is conditional on `include_full_markdown` and a successful read;
- `crawl.urls` and `crawl.sitemap_found` are conditional on the strategy (map, and the sitemap
  strategies, respectively);
- `fetch.metadata.section_matched` is conditional on `section` being set;
- an empty array is still a present, required field.

`cargo test --workspace` checks every captured payload deserializes into its Rust type,
re-serializes, and keeps the same key set. A renamed, dropped, or invented field fails the build.
Changing the contract therefore means changing the snapshots and the types together.

## Closed value sets

These are the value sets observed in the corpus. Rust enums may also contain source-derived
variants for cases no capture triggered; those are documented next to the variant.

| Tool | Path | Observed values |
|---|---|---|
| search | `status` | `partial`, `failed` (also `ok`, `empty`) |
| search | `reason` | `some_engines_failed`, `off_query`, `all_engines_failed` (also `no_results`) |
| search | `query_understanding.intent` | `code`, `docs`, `general`, `images`, `news`, `papers` |
| search | `engine_telemetry[].outcome` | `ok`, `error` (also `skipped`) |
| search | `engine_warnings[].code` | `error`, `timeout`, `off_query`, `http_429`, `http_400` |
| search | `results[].fetch_failed` | `stage_timeout`, `timeout`, `total_timeout` (the other three — `blocked_by_challenge`, `http_status`, `error` — are source-derived) |
| fetch | `fetch_method` | `browser`, `http` (also `cache`, `tls_impersonation`, `reddit_api`) |
| fetch | `content_completeness.level` | `partial`, `full` (also `shell`) |
| fetch | `content_completeness.reason` | `thin_content`, `content_verified` |
| fetch | `content_completeness.settled_by` | `budget`, `probe` |
| fetch | `actions[].type` | `click`, `type`, `wait`, `wait_for`, `scroll`, `screenshot` (source-derived: the reference's own set), plus `upload`, `drag`, `download` |
| fetch | `actions[].direction` | `down` (default), `up` |
| extract | `mode` | `metadata`, `tables`, `selector` (also `schema`, `structured`, `brand`, `site`; `schema` accepts `named_schema`) |
| diff | `hunks[].change_type` | `added`, `removed`, `modified` |
| find_similar | `method` | `fts5`, `hybrid` (also `search`, `vector`) |
| watch | `jobs[].status` | `active`, `paused` (also `errored`) |

## Compatibility

- Adding an optional field is compatible.
- Adding a value to a search-side `fetch_failed` set is a compatible addition: the reference reports
  that field as free text, so a client that talks to both must already tolerate new values.
- Renaming or removing a field is a breaking change: update the snapshots, the types, and this
  document in one change.
- `ferret tools --json`, `GET /v1/tools`, and `GET /openapi.json` always describe the current
  schemas.
