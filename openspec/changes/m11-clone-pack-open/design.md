# Design

## Scope

This change adds the `clone → pack → open` loop. The reference is **kage**:

| kage path | what it does | what this change takes from it |
|---|---|---|
| `clone/cloner.go` | page/asset workers, rewrite and write loop | the shape of the run, the enqueuing rules, the content-dedup trick |
| `clone/config.go` | defaults and policy knobs | the policy set, not the flag names |
| `clone/frontier.go` | visited/pending state | the two-set model and atomic JSON state |
| `clone/sitemap.go` | sitemap seeding | one-level sitemap-index walk with a deadline |
| `clone/stats.go` | progress counters and failures | the counters and the capped failure list |
| `urlx/urlx.go` | canonical URL ↔ mirror path | the mapping rules, re-derived |
| `asset/html.go`, `asset/css.go`, `asset/download.go` | reference rewriting and asset fetch | the reference sets and the policy, not the code |
| `sanitize/sanitize.go` | script/handler/metadata removal | the removal list |
| `pack/zim.go` | mirror walk, metadata, main page | the archive's content rules |
| `zim/writer.go`, `zim/reader.go`, `zim/format.go` | ZIM writer/reader | the on-disk format |
| `pack/serve.go` | ZIM HTTP handler | the main-page redirect and 404 rule |
| `cli/clone.go`, `cli/pack.go`, `cli/open.go` | command surface | the flags that matter, not all of them |

It is not a translation: the Go code is read for behaviour, then the Rust implementation is written
against the requirements in the spec deltas. Where a choice is different, the difference is recorded
below.

The work is sequenced in [`plan.md`](plan.md) as three independently reviewable slices: the archive
format and pack/open, the clone pipeline, then the concurrent crawl. Estimated size is in that file
because the reference's relevant code is about 6,800 lines and pretending this is a one-sitting
change would produce a one-sitting review of a security-sensitive crawler.

## Crate layout

Three crates, because the boundaries are real: the ZIM format is pure bytes, the clone is network and
filesystem, and packing/serving is the glue that knows both.

```
crates/ferret-zim/      pure format: header, entries, clusters, writer, reader
crates/ferret-clone/    url map, scope, HTML rewrite, asset policy, frontier, cloner
crates/ferret-pack/     mirror walk, ZIM metadata/main page, archive and directory handlers
```

Dependency direction: `ferret-clone` → `ferret-fetch`, `ferret-http`, `ferret-config`;
`ferret-pack` → `ferret-zim`, `ferret-clone` (for the reserved name and MIME helpers);
`ferret-cli` → all three. `ferret-zim` depends on nothing in the workspace.

### `ferret-zim`

- `format.rs`: the 80-byte header, magic/version, namespace bytes, compression codes, sentinel
  values, endian helpers.
- `writer.rs`: `Writer` holding entries in URL order, redirects, metadata; `build_plan()` assigns
  positions and emits sections in the order the format requires; `WriteTo` hashes with MD5 as it
  writes.
- `reader.rs`: `Reader` over `Read + Seek` (or `ReadAt` via a trait), binary search over the URL
  pointer list, cluster decompression, a `Mutex<HashMap<u32, Arc<Vec<u8>>>>` cluster cache,
  `main_page_ref`, `get`, `entry_at`.
- `codec.rs`: one process-wide zstd encoder/decoder; `encode` at a fixed level so a repack is
  deterministic on one binary.

The writer is a close reading of the format rather than of kage: a valid file must satisfy Kiwix
readers, and the Go comments explain *why* a field is what it is better than an independent guess
would. The reader only needs to read what this writer produces, plus `compNone` and `compZstd`;
XZ clusters are accepted on read (older writers use them); this writer emits only zstd or stored
clusters.

### `ferret-clone`

- `urlmap.rs`: canonicalisation, `MirrorPath` (page/asset), `relative`, `dir_of`, scope tests
  (same host/subdomain/prefix/exclude), page-vs-asset extension test, registrable-domain test.
- `rewrite.rs`: one HTML transform pass: resolve and rewrite references, strip code, collect
  discovered pages and assets.
- `sanitize.rs`: the removal list and the CSP injection; separate from rewriting so both are
  testable without a browser.
- `asset.rs`: the downloader (size cap, retries, CSS rewrite) and the policy (`want_asset`).
- `sitemap.rs`: `quick-xml` over `urlset` and `sitemapindex`, a bounded queue, a 20-second deadline.
- `frontier.rs`: seen/visited/pending sets, page and asset pending items, atomic JSON load/save.
- `cloner.rs`: the run loop, workers, counters, failures, resume/refresh/force.
- `render.rs`: the page-source abstraction. Production uses a browser session; tests use a fixture
  source; `--no-render` uses the HTTP tier. This is the seam that keeps the end-to-end test offline.

### `ferret-pack`

- `pack.rs`: walk the mirror, classify MIME, read pages, choose the main page, synthesise an index,
  add metadata, write the archive atomically.
- `serve.rs`: two handlers with the same `Request → Response` shape as `ferret-serve`'s router:
  `archive_handler(&zim::Reader)` and `directory_handler(&Path, reserved)`. Both are functions so
  tests replay requests without binding a port.
- `open.rs`: address selection, browser launch, Ctrl-C, the server loop.
- `mime.rs`: extension → MIME, a table for the common web types with `mime_guess` as the fallback.

## Decisions

### D1 — clone does not reuse `Fetcher::fetch`

`Fetcher::fetch` is a page-reading tool: it extracts markdown, applies the content-completeness
policy, writes a row to SQLite, and returns a payload shaped for the tool contract. A clone needs the
rendered HTML, wants no cache row per page, and has a different failure policy (a broken page is
counted, not returned as a tool failure).

So the clone reuses the *parts*: `BrowserManager`/`BrowserSession`, `robots`, `ssrf`, and
`HttpClient`. It lives in `ferret-clone`, not behind `Fetcher`.

The one change in `ferret-fetch` is that `browser_attempt` fills `raw_html`. The field already exists
and the HTTP rung fills it; leaving the browser rung as `None` would make the clone parse the DOM
twice or duplicate the navigation code.

### D2 — HTML is rewritten with `lol_html`

kage parses with `x/net/html` and mutates a DOM. The equivalent choice here is a streaming rewriter
(`lol_html`), not `scraper`: `scraper` can read but cannot serialise a modified tree, and the
`html5ever` + `markup5ever_rcdom` combination would add a second parser/version to the tree.

The transform pipeline, in one pass over the document:

1. `<base href>`: record it, remove the element. It is in `<head>` before the references it affects,
   so document order is enough.
2. Page references: `<a>`, `<area>` `href`; `<iframe>`, `<frame>` `src`; `<link rel=stylesheet|icon|
   apple-touch-icon|mask-icon|manifest|preload|prefetch>` `href`; `<img>`, `<source>` `src` and
   `srcset`; `<video>` `src`/`poster`; `<audio>`, `<track>`, `<embed>` `src`; `<object>` `data`.
3. CSS references: `<style>` text and every `style` attribute, plus downloaded `.css` bytes, through
   the same `url(...)` and `@import` rewriter.
4. Removal: `<script>`, `<noscript>` (default), `meta[http-equiv=refresh]`, dead
   `preconnect`/`dns-prefetch`/`modulepreload`/script `preload` links, conditional comments,
   `on*` attributes, `javascript:` URLs (replaced with `#` for links and an empty value elsewhere).
5. Injection: a restrictive `Content-Security-Policy` meta tag. The removal list is a denylist; a CSP
   is the backstop that makes an unremoved script fail closed.

`lol_html`'s text handlers can see a `<style>` body split across chunks. The handler buffers per
style element and replaces the body on the end tag; CSS is small enough that this is not a memory
concern. A test fixture with a deliberately chunk-splitting stylesheet pins the behaviour.

If `lol_html` turns out to mangle a construct the fixtures care about, the fallback is
`html5ever` + `markup5ever_rcdom`; that is a `rewrite.rs` change only, and it is why the transform is
behind one module boundary.

### D3 — the URL map is the contract, and it is pure

Every page and asset goes through one canonicalisation and one path function. The rules:

- lowercase scheme/host, drop a default port, drop the fragment, clean the path while keeping a
  meaningful trailing slash;
- a page maps to `<path>/index.html`, with `index.html`/`index.htm` collapsed into the directory, so
  `/`, `/index.html` and `/docs/`/`/docs/index.html` are one page each;
- a query string is folded into the filename as `__q-<6 hex of sha256(query)>` before the extension,
  so `?page=2` variants are distinct files;
- an asset maps under `<reserved>/<host>/<path>`; a directory-like asset path becomes `index`;
- a subdomain page is prefixed with its host so it cannot collide with the seed's tree;
- every written path is checked against the mirror root after joining; a path that escapes is a
  hard error, not a skipped write;
- a path segment longer than 200 bytes is truncated and given a hash suffix; characters illegal on
  Windows are percent-encoded. This is stricter than kage and exists so a mirror created on Linux can
  be copied to a laptop.

The function is pure and tested as a table. That is what lets a page worker rewrite a link to an
asset's local path before the asset has been downloaded: both sides already agree where it will live.

### D4 — the frontier persists pages and assets, not only pages

kage's state file remembers visited and pending pages. That is almost enough, and it has a small
hole: a page can be written before its assets finish, and a resumed run skips the page, so the asset
is never retried.

This change stores typed pending items:

```json
{
  "version": 1,
  "seed": "https://example.com/",
  "visited": ["index.html", "docs/index.html"],
  "pending": [
    {"kind": "page", "url": "https://example.com/about", "depth": 1},
    {"kind": "asset", "url": "https://example.com/a.css", "referer": "https://example.com/"}
  ]
}
```

The file lives at `<mirror>/<reserved>/state.json`, written temp-then-rename. A load failure is a
warning, not a fatal error: a corrupt state file must not make a mirror unopenable. `--force` deletes
the host tree before a run; `--refresh` keeps it and ignores the visited set for pages.

### D5 — workers are a coordinator with two JoinSets

A direct port of kage's wait-group + channel design is possible but awkward in Rust. The run loop is
instead a coordinator:

```
while work remains or tasks are in flight:
    while page_tasks.len() < page_workers and pending_pages has an item:
        spawn render_page(item) on page_tasks
    while asset_tasks.len() < asset_workers and pending_assets has an item:
        spawn fetch_asset(item) on asset_tasks
    await the next completion from either set
    apply its discoveries to the frontier
    if max_pages is reached, stop taking page items (assets continue)
```

- Page jobs share one `BrowserSession`; each job opens its own page. The default is 2 page workers,
  not 4: a browser is the expensive resource, and a mirror is not a latency-sensitive request.
- Asset workers share the `HttpClient`; the two `JoinSet` sizes are the concurrency bound.
- Cancellation (Ctrl-C) stops spawning, aborts in-flight tasks, saves state, and reports what is
  unfinished. A page that was mid-write is removed on the next `--refresh`; a half-written file is
  never marked visited because the state save only records completed pages.

Counters and the failure list live in the coordinator, so no atomics are needed. The progress line is
a `tracing`/stderr ticker over a snapshot of the counters.

### D6 — asset policy is decided from the URL first

`want_asset(url)` is a pure predicate: same registrable domain as the seed (unless
`--all-asset-hosts`), extension not in the skip set (video, installers, archives, PDF), and not a
`data:`/fragment reference. The decision happens before the download, so the page can keep the live
URL without waiting.

The download then enforces the byte cap. A `Content-Length` over the cap is refused before reading;
a chunked body is read to one byte past the cap, and if it is over, **nothing is written** and the
asset is counted as skipped. Truncating an image or a video produces a corrupt mirror that looks
complete, which is worse than a missing file the summary names.

Retries: three attempts with a short backoff for 403/429/5xx and transport errors, matching the
reference's observation that bot protection often refuses the first request of a burst. A 404 is not
retried.

### D7 — the ZIM writer is deterministic by construction

The writer's plan is computed once and emitted in the format's fixed order: header, MIME list, URL
pointers, title pointers, cluster pointers, directory entries in URL order, clusters, checksum. All
cross-references are absolute positions.

Determinism comes from three things: entries sorted by `namespace || url` (byte order), metadata
values passed in from the CLI rather than read from the clock, and the UUID being an MD5 over each
entry's key, length and bytes. Packing the same mirror twice on the same binary therefore produces
the same bytes.

Text MIME types are packed into zstd clusters, everything else into stored clusters, with a 2 MiB
cap per cluster (except a single blob larger than the cap, which gets its own). The 2 MiB choice is
the reference's: it balances compression ratio against the cost of inflating a cluster to read one
small image.

### D8 — `open` is a viewer, `serve` is the daemon

webferret already has `ferret serve` for the REST surface. kage's `serve` previews a mirror. Reusing
the name would make one command mean two incompatible things, so the mirror preview lives under
`ferret open`, which accepts either a directory or a `.zim`.

- Archive handler: `/` returns a 302 to the main page's content path when the main page is a `C/`
  entry; this is not cosmetic. The saved HTML's relative asset URLs were computed for the page's
  nested path, so serving those bytes at `/` resolves them against the wrong base and 404s the page's
  CSS. Every other path is a direct `C/<path>` lookup; a miss is a 404.
- Directory handler: resolve the path against the root, reject `..` after canonicalisation, append
  `index.html` for a directory, refuse the reserved state file, serve with a MIME type. This is not
  `http.FileServer` because the state file is inside the mirror and must not be published.
- The server binds `127.0.0.1:0` by default (a free port, printed to stderr) and only binds a
  non-loopback address when `--addr` names one. A browser is launched unless `--no-open`.
- Both handlers are `fn(Request) -> Response` so the offline test can replay requests without a
  socket, the same design `ferret-serve/src/router.rs` uses.

`--format binary` is included: a 24-byte trailer (`FERROFF1`, u64 length, `FERROFF1`) after the base
executable and the ZIM, and a startup check before argument parsing. It needs no platform bundle; the
same bytes work wherever the base executable runs. Desktop app bundles are deliberately not built:
the binary is the portable artifact and a launcher wrapper is not needed for the offline use case.

### D9 — rendering is a seam, not a hard dependency on Chrome

The clone's page source is a small trait:

```rust
#[async_trait]
trait PageSource {
    async fn render(&self, url: &Url) -> Result<RenderedPage, PageError>;
    async fn close(self);
}
```

- `BrowserPageSource` wraps a `BrowserSession` and is what the CLI uses by default.
- `HttpPageSource` fetches the raw HTML through `HttpClient` and is selected by `--no-render`.
- `FixturePageSource` (test-only) maps URLs to HTML strings.

This is what lets `cargo test --workspace` cover clone → pack → open without a managed Chrome. The
browser path is covered by the existing browser tests and by a live manual check; it is not pretended
to be exercised offline.

`--no-render` is also useful in its own right: a static docs site does not need a browser, and the
clone is much faster without one. It is a documented difference from kage, which always renders.

### D10 — SSRF and scope are enforced at enqueue and at fetch

Every page and asset URL passes `ssrf::guard_fetch_url` (literal addresses) before it is queued, and
the resolved-address guard before the socket opens. The existing limitation is inherited and stated:
redirect hops inside the browser are not re-guarded, and the socket is not pinned to the validated
address. The clone does not claim otherwise.

Scope is separate from SSRF: a URL can be public and still out of scope. `InScope` is checked when a
page is offered to the frontier, not when it is written, so an out-of-scope page is never queued.
The resolve base for a page is the post-redirect URL only when that URL is still in scope; otherwise
the page's own URL is used, which keeps an apex→www redirect from silently ending the crawl.

### D11 — the CLI stays CLI-only

No MCP tool, no REST route. A clone is a long-running job with a progress stream and a filesystem
result; the MCP contract is request/response JSON. Adding it would need a job model (start, poll,
cancel, result) that is its own change. The eight-tool roster and the snapshot corpus are untouched.

### D21 — obstruction overlays are removed by name, not by shape

A clone captures the DOM after JavaScript has run. A consent banner that was visible during capture is
therefore ordinary markup; removing `<script>` cannot undo it, and its buttons stop working. The
sanitizer removes a curated list of consent, age-gate, newsletter, chat and smart-banner ids, classes
and `data-*` markers. It does not remove every `.modal`, `[role=dialog]` or element whose class contains
"cookie": that would delete search dialogs, navigation drawers, lightboxes and real content. The same
list is installed as CSS in the live page before the snapshot, so a late or shadow-hosted overlay is
hidden while its JavaScript can still re-create it. Removing an overlay also releases the body/html
scroll lock and injects `#ferret-overlays` as the backstop. `--keep-overlays` preserves the original
markup for archival fidelity, and `--hide-selector` adds a site-specific CSS rule for an overlay this
build does not know.

### D13 — full text is a private Tantivy index, not Xapian

Kiwix's full-text index is a single-file Xapian database in `X/fulltext/xapian`. Building it would
mean linking a GPL C++ library into an Apache-2.0 binary or shipping a GPL subprocess, and it would
make a pack non-deterministic. This change instead builds a Tantivy index, zips its directory into
`X/ferret/tantivy`, and teaches `ferret open` a `/search?q=` route. Kiwix ignores the entry; the
archive remains a normal ZIM for browsing. `--index` is opt-in, so a deterministic pack stays
deterministic when it is absent.

### D12 — the browser session needs four things the clone cannot fake

`ferret-fetch::browser::session` is a good fetch renderer and an incomplete clone renderer. Four gaps
matter, and all four are read from kage's `browser/pool.go`:

1. **The doctype is lost.** Chrome's `content()` is the `outerHTML` of `<html>`, and a doctype is a
   sibling of `<html>`, not a child. Without restoring it, every saved page renders in quirks mode and
   the `<meta charset>` loses authority. The session reads `document.doctype` and rebuilds the exact
   source form, rejecting names or identifiers that could break the token.
2. **A non-HTML navigation is not detected.** A link with no extension can reach a PDF or a zip. The
   session watches the first `Document` response's MIME type and returns `RenderError::NotHtml`, so
   the clone hands the URL to the asset policy instead of saving a broken page.
3. **Downloads are not denied.** Chrome would save a binary to the user's Downloads directory, a
   side effect a crawl must never have. The session calls `Browser.setDownloadBehavior(Deny)` once.
4. **Lazy content is not scrolled.** The optional scroll pass uses the same rule as kage: find the
   real scroller, stop after a run of no-progress ticks, and return to the top. It is a page script
   with a budget, not a Rust loop, because the render timeout applies to the whole page handle.

These live in `ferret-fetch`, behind a `RenderOptions` that defaults to today's behaviour. The clone
is the only caller that turns them on.

## Configuration

New `ferret-config` fields, all overridable by `FERRET_*`:

| field | default | meaning |
|---|---|---|
| `mirror_dir` | `$FERRET_DATA_DIR/mirrors` | where `clone` writes and bare-host `pack` looks |
| `clone_reserved` | `_ferret` | the reserved directory inside a mirror |
| `clone_page_workers` | 2 | concurrent render sources |
| `clone_asset_workers` | 4 | concurrent asset downloads |
| `clone_max_asset_bytes` | 25 MiB | per-asset cap |

`--out`, `--reserved`, `--max-pages`, `--max-depth`, `--workers`, `--asset-workers`,
`--max-asset-mb`, `--keep-media`, `--skip-ext`, `--all-asset-hosts`, `--timeout`, `--settle`,
`--render-timeout`, `--scroll`, `--keep-noscript`, `--mobile`, `--keep-overlays`,
`--browser-pages`, `--chrome`, `--headful`, `--control-url`, `--subdomains`, `--scope-prefix`, `--exclude`, `--no-robots`,
`--crawl-delay`, `--no-sitemap`, `--refresh`, `--force`, `--no-resume`, `--no-render` are per-run
overrides. `--max-asset-mb` falls back to `clone_max_asset_bytes` when omitted.

## Testing

| layer | what it proves | where |
|---|---|---|
| unit | URL↔path table, scope, query folding, path safety, long-segment truncation | `ferret-clone/src/urlmap.rs` tests |
| unit | rewrite sets, sanitisation, CSP, CSS `url()`/`@import`, srcset, base href | `ferret-clone/src/rewrite.rs` tests + HTML fixtures |
| unit | asset policy, size cap, CSS detection, retry classification | `ferret-clone/src/asset.rs` tests |
| unit | frontier round-trip, corrupt state, pending pages and assets | `ferret-clone/src/frontier.rs` tests |
| unit | header bytes, directory entry bytes, cluster offsets, redirects, title index, UUID determinism | `ferret-zim/src/*.rs` tests |
| unit | writer→reader round-trip for text/binary/no-compress/redirect/empty | `ferret-zim/tests/roundtrip.rs` |
| unit | MIME table, main-page selection, synthetic index, metadata, reserved exclusion | `ferret-pack/src/pack.rs` tests |
| unit | archive handler: `/` redirect, content type, 404, path mapping; directory handler: index, traversal, state 404 | `ferret-pack/src/serve.rs` tests |
| integration, offline | fixture site → clone (HTTP source) → pack → open handler → assert every page and asset | `crates/ferret-pack/tests/offline_loop.rs` |
| integration, offline | clone with a fixture renderer proves the browser path uses the same pipeline | `ferret-clone/tests/render_seam.rs` |
| manual, live | real site clone with a managed browser, then `ferret open` | documented in `docs/spec/clone.md` |

Snapshot regression is unchanged: no tool payload changes, so `cargo test --workspace` must stay
green without touching `testdata/snapshots/`.

## Risks

| risk | mitigation |
|---|---|
| a sanitisation miss leaves executable code | denylist + restrictive CSP meta + fixtures for the known carriers (inline handlers, SVG onload, conditional comments, meta refresh, javascript: URLs) |
| many pages in one browser is heavy | default 2 page workers, configurable; pages are reused from a pool bounded by `--browser-pages` |
| a huge or hostile page exhausts memory | the HTTP body cap already exists; the browser's DOM is bounded by the render timeout; asset bodies are capped |
| an overlay rule deletes real content | the list is exact ids/classes/data markers; a functional dialog fixture pins the boundary, and `--keep-overlays` disables removal |
| URL paths are long or illegal on another OS | segment truncation + hash suffix, percent-encoding of illegal characters, path-escape refusal |
| case-insensitive filesystems collide `/A` and `/a` | uppercase segments receive a stable `__c-` suffix, so the two URLs map to distinct files |
| ZIM compatibility cannot be proven offline | the reader and writer are tested against the format's byte layout, and a manual Kiwix check is part of the change's close-out; the archive is not claimed to carry a full-text index |
| the clone re-implements crawl politeness and drifts from `crawl` | it imports `robots` rather than reparsing, and `Crawl-delay` is the same per-host interval; a test pins both |
| `--no-render` becomes the only tested path | the integration test uses the fixture renderer seam, and the browser path shares the post-render pipeline; the live manual check is named, not implied |
