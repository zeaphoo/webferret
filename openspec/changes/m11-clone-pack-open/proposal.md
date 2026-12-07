# Proposal

## Why

webferret can read pages, but it cannot keep a whole site. `crawl` walks an origin and returns
markdown that lives in SQLite; it throws away the rendered HTML, never downloads CSS or images, and
has no on-disk artifact a person can open a year later. The reference implementation for this
change is **kage**, whose `clone/`, `urlx/`, `asset/`, `sanitize/`, `pack/`, `zim/` and `cli/clone.go`,
`cli/pack.go`, `cli/open.go` provide the model: render each page, strip the JavaScript, localise the
assets, write a browsable mirror, then collapse it into one ZIM archive that can be served offline.

The gap matters because every other webferret feature assumes the page will still be reachable. A
mirror is the one output that survives the site going away, and a ZIM is the one artifact that can be
handed to a reader without a directory of ten thousand files. This change adds that loop:

```
ferret clone <url>      # live site -> mirror directory
ferret pack <mirror>    # mirror directory -> one .zim
ferret open <path>      # .zim or mirror -> local HTTP server
```

The reference is about 6,800 relevant non-test lines, so this is not a one-sitting change. It is
delivered in three reviewable slices, detailed in [`plan.md`](plan.md): the ZIM format with pack/open,
the clone pipeline on a single page, then the concurrent/resumable crawl.

## What Changes

- **A new `clone` CLI command.** A breadth-first, robots-aware crawl whose output is a mirror under
  `<out>/<host>/`: rendered HTML with every script, event handler, `javascript:` URL and meta-refresh
  removed; CSS, images and fonts downloaded and rewritten to relative local paths. Includes a
  deterministic URL-to-path mapping, page and asset dedup, resume state, sitemap seeding, asset size
  and extension policy, and a progress line on stderr.
- **A new `pack` CLI command.** Walk a mirror, build a standards-compatible ZIM archive (content
  entries, MIME list, clusters, title index, `M/` metadata, `W/mainPage` redirect, deterministic
  UUID), with text clusters zstd-compressed and binary clusters stored. `--format binary` appends that
  archive to a copy of `ferret` with a magic trailer; the packed executable opens the site on startup.
  `--app` wraps that executable in a macOS `.app` or Linux `.AppDir` launcher.
- **A new `open` CLI command.** Serve a `.zim` archive or a mirror directory over loopback HTTP and
  open the system browser. For a ZIM, `/` redirects to the archive's main page so relative asset
  URLs resolve; for a directory, a static file server is enough.
- **Reuse, not a second crawler.** The clone reuses `ferret-fetch`'s robots parser, SSRF guards,
  browser manager and HTTP transport. It does not call `Fetcher::fetch` for pages because that path
  returns markdown and writes to the SQLite cache; the clone needs the rendered HTML and its own
  on-disk state.
- **`fetch`'s browser rung starts returning `raw_html`.** The field already exists and the HTTP rung
  fills it; the browser rung currently leaves it `None`, which would force the clone to parse the DOM
  twice or duplicate the navigation code.
- **CLI-only for now.** No MCP tool and no REST route. A clone is a long-running filesystem job with a
  progress stream, which is the wrong shape for a request/response tool call. The tool roster stays at
  eight.

## Capabilities

### New Capabilities

- `clone/mirror`: turning a live site into a script-free mirror on disk — scope, render, rewrite,
  localise assets, dedup, resume, and the asset policy.
- `pack/zim`: turning a mirror into one ZIM archive — deterministic layout, cluster compression,
  metadata, main page, and the refusals.
- `open/serve`: serving a mirror or a ZIM archive to a browser — path mapping, main-page redirect,
  loopback binding, and the difference from `ferret serve`.

### Modified Capabilities

None. The browser rung's `raw_html` becomes populated for same-process callers, but `raw_html` is
not on the wire payload, so no fetch requirement changes. The eight-tool contract is untouched.

## Impact

- **New crates**: `ferret-clone` (mirror crawl and rewrite), `ferret-zim` (ZIM writer/reader, pure),
  `ferret-pack` (mirror traversal and the pack/open glue). `ferret-fetch` gains one field assignment
  and a small HTML-return helper.
- **CLI**: `ferret clone`, `ferret pack`, `ferret open`. `ferret serve` keeps its current meaning
  (the REST daemon) — this change does **not** overload it, because kage's `serve` and webferret's
  `serve` are different commands with the same spelling.
- **Dependencies**: `lol_html` (HTML parse/rewrite/serialise), `publicsuffix` (registrable-domain
  asset policy), `md-5` (ZIM checksum and deterministic UUID), `zstd` (text clusters),
  `quick-xml` (sitemaps), `walkdir` + `mime_guess` (pack traversal). All are present in the local
  cargo cache; no new network service.
- **Config**: a mirror root (default `$FERRET_DATA_DIR/mirrors`), the reserved directory name
  (`_ferret`), and clone defaults (workers, max pages, asset byte cap). Per-run flags override them.
- **Docs**: `docs/spec/clone.md`, `docs/spec/pack.md`, `docs/spec/open.md`; the stage ledger gains
  this change.

## Not covered

- **Incremental cluster compression.** `--incremental` reuses compressed clusters from a sidecar.
- **Bundle icons, `.icns`/PNG generation, and invoking `appimagetool`.** `--app` builds the `.app` and
  `.AppDir` layouts, and the ZIM carries the mirror's favicon; producing bundle icon assets is a
  separate change.
- **Native webview window**, icon extraction, favicon metadata, incremental cluster cache, XZ
  cluster reading, and ZIM full-text search indexes.
- **Byte-for-byte parity with kage.** The file format follows the ZIM specification and is readable by
  Kiwix-class readers; the mirror's exact HTML sanitisation and asset selection are webferret's own
  behaviour, documented in its spec, not a reimplementation of kage's line by line.
- **A `clone` MCP tool or REST route.** Recorded above; the eight-tool contract is unchanged.

## Parity layer this change is accountable for

**Unit and offline integration tests.** There is no captured wire payload to compare against: these
commands write files and serve bytes, not JSON envelopes. The acceptance surface is therefore:

- unit tests for URL→path mapping, rewrite/CSS rules, ZIM layout, and asset policy;
- an offline end-to-end test over a local HTTP fixture server for clone → pack → open;
- a `cargo test --workspace` run that keeps snapshot regression green.
