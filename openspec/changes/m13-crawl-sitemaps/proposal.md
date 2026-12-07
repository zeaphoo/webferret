# Proposal — m13: sitemap and map crawls, polite waves, conditional revalidation

## Why

`crawl` walks links and stops. A documentation site with a complete sitemap and no useful link
graph — which is most generated docs — answers with the seed and whatever it happens to link, and
`strategy: sitemap|map|auto` is a notice. Two smaller gaps have the same shape:

- requests are serial with a delay only when `robots.txt` asks for one, so a crawl is either slower
  than it needs to be or not polite at all;
- the `crawl_etags` table exists (the reference's schema) and nothing writes to it, so a re-crawl
  downloads every page again;
- `watch` persists a `selector` and ignores it, so a caller who asked to watch a release-notes block
  actually watches the whole page.

## What Changes

- **`strategy: sitemap`** seeds the frontier from the site's sitemaps (robots `Sitemap:` lines plus
  a `/sitemap.xml` probe), one index level, freshest first.
- **`strategy: map`** answers with `urls[]` and no page bodies; **`strategy: auto`** uses sitemaps
  when they answer and link traversal otherwise.
- **Polite waves.** A crawl runs up to `crawl_concurrency` requests at once behind a per-origin
  start gate of `crawl_delay_ms` (a `Crawl-delay` raises it). Both are configuration.
- **Conditional revalidation.** The stored `etag` / `last_modified` goes out as
  `If-None-Match` / `If-Modified-Since`; a `304` reuses the stored copy and is never written over it.
- **`watch` applies `selector`.** Every match's text, whitespace-collapsed, is the hashed and
  diffed view; a selector that matches nothing is a failed check, not an empty view.
- **New optional response fields** on `crawl`: `urls[]` and `sitemap_found`. Absent unless the
  strategy produces them, so captured payloads round-trip unchanged.

## What is NOT covered

- **Rendering.** A crawl still reads with `render: false`.
- **Cross-origin crawling.** The frontier stays on the seed origin.
- **Sitemap recursion.** An index is followed one level.
- **A background scheduler for watch.** Checks still run on request or opportunistically.

## Capabilities

- `crawl/sitemaps`: discovery, parsing, ordering, scope, and the map answer.
- `crawl/traversal` (delta): waves, pacing, conditional revalidation.
- `watch/selector` (delta): the selector applies to the checked text.

## Accountability

- **Snapshot regression**: unchanged. Both new crawl fields are optional and absent in the
  captures.
- **Integration tests against a loopback server**: sitemap, map and auto, plus a two-run ETag test.
- **Unit tests**: sitemap parsing/ordering/candidates, selector text, config defaults.
