# `clone`

Turn a live site into a browsable mirror: rendered HTML with every script removed, and stylesheets,
images and fonts rewritten to local paths.

## Input and output

`ferret clone <url>` accepts a bare host (assumed HTTPS) or an absolute URL. The mirror lands in
`<out>/<seed-host>/`; `--out` defaults to `$FERRET_DATA_DIR/mirrors`. The reserved directory
(`_ferret`, `--reserved`) holds localised assets and `state.json`.

Two work sets run concurrently: page renders and asset downloads. `--workers` (default from
`clone_page_workers`, 2) bounds page jobs; `--asset-workers` (default 4) bounds asset jobs. A job
takes one item, does its work, and returns; the coordinator only fills the sets and reaps
completions.

A clone needs a `PageSource`:

| source | selected by | behaviour |
|---|---|---|
| managed Chrome | default | render the final DOM; fails before writing when no browser is installed |
| plain HTTP | `--no-render` | read the raw HTML; a static docs site needs no browser |

The fixture source exists only for tests. It feeds the same post-render pipeline, which is why the
offline suite can prove clone → pack → open without a managed Chrome.

Browser mode accepts `--chrome PATH`, `--headful`, `--control-url URL`, `--browser-pages N`,
`--settle MS`, `--render-timeout SECS`, `--scroll` and `--keep-overlays`. `--chrome` is a per-run
override and does not mutate the environment; `--control-url` attaches to an existing DevTools
endpoint instead of launching. The page pool keeps at most `--browser-pages` pages (8 by default) for
reuse.

## Scope and politeness

- Same host by default; `--subdomains` widens it.
- `--scope-prefix` is a path prefix (`/docs` does not match `/documentation`).
- `--exclude` skips a path and its descendants.
- `--max-depth` (0 = unlimited) is measured from the seed; `--max-pages` caps pages queued for the
  run, not renders — a page that fails has already spent its slot. A page discovered after the budget is
  spent is recorded as pending in `state.json`, with its local link written, so a later run with a
  larger budget can fetch it.
- `robots.txt` is honoured by default; the longest rule wins and `Allow` wins a tie. `Crawl-delay` is
  a per-host interval, overridable with `--crawl-delay`.
- `--no-sitemap` disables seeding from `Sitemap:` lines and `/sitemap.xml`; the walk follows one
  level of a sitemap index, scope-checks every URL, and stops at a 20-second deadline.

## Page processing

1. robots check, then crawl-delay wait, then the SSRF guards (literal, then resolved).
2. render through the selected source.
3. a `NotHtml` response is handed to the asset policy rather than saved as an empty page.
4. resolve references against the document `<base>` first, then the post-redirect URL when it is
   still in scope, then the URL that was enqueued. The page is written under the **enqueued** URL's
   path so an existing offline link keeps resolving after a server redirect.
5. hide known consent/chat/newsletter overlays in the live document before the snapshot, then
   rewrite and sanitise, write, mark visited, offer the discovered pages and assets.
6. normalise the charset: every saved page is UTF-8, so a source `<meta charset>` or legacy
   `Content-Type` charset is rewritten to `utf-8`; a missing declaration is inserted at the start of
   `<head>`.

A page that fails stays pending; a resumed run retries it. A robots-disallowed page is marked done so
a resume does not fetch it again.

## What is removed and what is injected

Removed: `<script>`, `<noscript>` (unless `--keep-noscript`), `meta refresh`,
preconnect/dns-prefetch/modulepreload and script preloads, conditional comments, `on*` attributes, and
`javascript:` attribute values (`href` becomes `#`; other carriers lose the attribute). With
`--keep-noscript`, the element is unwrapped so its fallback content survives the script removal.

Known obstruction overlays are removed by default: consent/CMP banners, age gates, newsletter modals,
chat widgets and app smart banners. The list is exact (ids, classes and known `data-*` markers), not a
wildcard over `.modal` or `[role=dialog]`, so search dialogs, navigation drawers, image lightboxes and
table-of-contents popovers survive. `--keep-overlays` preserves the original markup for archival
fidelity. A site-specific overlay can be hidden with `--hide-selector CSS_SELECTOR` (repeatable); it
is hidden rather than removed because an arbitrary selector has no known body-lock cleanup. Removal
also clears the `modal-open`/`no-scroll`/`overflow-hidden` classes and inline scroll lock left on
`<body>`/`<html>`; otherwise a page can look unblocked but still refuse to scroll. The final summary
reports how many overlays were removed.

Injected: a restrictive `Content-Security-Policy` meta tag. The removal list is a denylist; the CSP is
the backstop that makes an unknown carrier fail closed. `frame-src` and `object-src` allow `'self'`
because rewritten local iframes and objects are part of the mirror. When overlays are removed, a
`#ferret-overlays` style also keeps any late or shadow-hosted match hidden and restores scrolling.

`--mobile` adds a viewport declaration and a small readable-layout stylesheet for legacy, font-era
sites. Both are idempotent and carry a marker so a second rewrite does not duplicate them.

The doctype is preserved. A page that had none keeps none.

## References and paths

Rewritten: `a`/`area` `href`; `iframe`/`frame` `src`; downloadable `link rel` `href`; `img`/`source`
`src` and `srcset`; `video` `src`/`poster`; `audio`/`track`/`embed` `src`; `object` `data`; inline
`style`; `<style>` bodies; downloaded stylesheets' `url()` and `@import`.

Path rules:

- `/` and `/index.html` are one page; `/docs/`, `/docs` and `/docs/index.html` are one page.
- A query string is folded into the filename as `__q-<6 hex of sha256(query)>`, before the extension.
- Assets live under `_ferret/<host>/<path>`; a directory-like asset path becomes `index`.
- A subdomain page is prefixed with its host so it cannot collide with the seed's tree.
- A path segment is decoded once; `.`/`..` and embedded separators are refused; illegal filename
  characters are percent-encoded; a segment over 200 bytes is truncated with a stable `__h-` hash.
- A path that would escape the mirror root is refused, not skipped.

The registrable-domain test uses a curated multi-part-suffix table, not the full Public Suffix List.
A wrong answer makes an asset conservative (left remote), never unsafe.

## Assets

`want_asset` is decided from the URL before bytes move: same registrable domain as the seed (unless
`--all-asset-hosts`), extension not in the bulk-media/installer/archive/PDF set (unless
`--keep-media`), and not an explicitly skipped extension.

The downloader enforces the per-asset cap: `--max-asset-mb` when given, otherwise
`clone_max_asset_bytes` from configuration. A `Content-Length` over the cap is refused before
reading; a chunked body is read to the cap and, if over, **nothing is written**. A 403/408/425/429/5xx or
transport error is retried with 500 ms/1 s/2 s backoff; a 404 is not.

## Dedup

A page is keyed by its output path, an asset by its local path, so one resource reached over `http`
and `https` is processed once. Identical page bytes are stored once with a hard link; a filesystem
that refuses the link falls back to writing the bytes. `page_paths` counts distinct paths ignoring
query strings, and `pages_linked` counts the hard-linked duplicates.

## Resume

`state.json` records visited page keys and typed pending items (page **and** asset), including pages
that were discovered but not fetched because the page budget was spent. It is written temp-then-rename
at the end of a run, including an interrupted one. A missing file is a fresh run; a corrupt or
future-version file is a warning, never a refusal.

| flag | effect |
|---|---|
| `--refresh` | re-render pages in place; keep unrelated files |
| `--force` | delete the host tree first |
| `--no-resume` | neither read nor write state |
| Ctrl-C | stop taking work, save state, leave unfinished items for the next run |

## Limits and known gaps

- **The default worker counts are conservative** (2 pages, 4 assets): a browser is the expensive
  resource. Page jobs share one browser session and reuse pages from a small pool; a page is
  navigated to `about:blank` before it is returned, and the pool is capped by `--browser-pages`
  (8 by default).
- **Redirect hops inside the browser** are not re-guarded, and the socket is not pinned to the
  validated address. This is inherited from `fetch` and stated rather than hidden.
- A failed asset is recorded and not retried on the next run; a failed page is.
- The browser path's doctype, non-HTML, download-denial, scroll, headful and control-URL options
  are implemented, but the live CDP behaviour is checked manually, not in the offline suite.
- The `--mobile` stylesheet is intentionally small and opinionated; it is not a general responsive
  redesign.

## Acceptance

| pin | means |
|---|---|
| `testdata/mirrors/mini`-style fixture clones with `--no-render` | the HTTP source path |
| the saved page has no script, handler, or `javascript:` URL | `no_script_survives`, `a_javascript_href_is_neutralised` |
| a nested page's asset link resolves from its own directory | `a_nested_page_links_to_a_root_asset` |
| a third-party asset is left remote, an oversized one is not written | policy and cap tests |
| a second run skips visited pages | `a_second_run_skips_visited_pages` |
| a known consent overlay and its body scroll lock are removed | `a_known_consent_overlay_is_removed_and_scroll_is_released` |
| a functional dialog is not treated as consent | `a_functional_dialog_is_kept_when_overlays_are_removed` |
| `--keep-overlays` preserves the original markup | `keep_overlays_preserves_the_markup` |
| an over-budget page is kept for the next run | `a_page_over_the_budget_is_kept_for_the_next_run` |
| no-script and mobile options reach the output | `mobile_and_noscript_options_reach_the_written_page` |
| a stale charset is rewritten and a missing one inserted | `a_source_charset_is_rewritten_to_utf8`, `a_page_without_a_charset_gets_one` |
| an interrupted run leaves pending work in `state.json` | frontier tests |
| clone → pack → archive handler serves the same page and asset | `clone_no_render_writes_a_script_free_mirror` |
