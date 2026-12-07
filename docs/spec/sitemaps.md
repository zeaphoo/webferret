# Sitemap discovery

`crawl --strategy=sitemap`, `strategy=map` and `strategy=auto` seed themselves from the sitemaps a
site advertises. A sitemap is a hint, never a permission: every URL it names still passes
`robots.txt`, the scope filter and the caller's include/exclude patterns.

## Where candidates come from

1. Every `Sitemap:` line in the origin's `robots.txt`, in document order.
2. `<origin>/sitemap.xml`, appended unless it is already in that list.

Discovery is best-effort. A missing `robots.txt`, a 404 for the probe, an HTML error page where XML
was expected, or a timeout all mean "no sitemap", and the crawl proceeds. A discovery failure never
fails the crawl.

## Limits

| bound | value | why |
|---|---|---|
| total discovery time | 20 s | a bounded crawl must not spend its budget before fetching a page |
| sitemap documents | 10 | an index can name thousands; ten covers a large site |
| accepted URLs | 5 000 | enough to sort and cap by `max_pages`, and bounded memory |

## Parsing

The root element decides the interpretation:

| document | answer |
|---|---|
| contains `<sitemapindex` | its `<loc>` elements are child sitemap URLs, followed **one level** |
| contains `<urlset` or `<loc>` | each `<url>` block contributes a URL, plus `lastmod` and `priority` when present |
| anything else | empty |

Parsing is deliberately tolerant: a BOM, namespace prefixes, comments and unescaped ampersands are
all ignored, and a block without a `<loc>` is dropped rather than failing the document. The parser
does not validate XML; the documents in the wild do not either.

## Ordering

Sitemap URLs are sorted so a page budget keeps the pages a site last touched:

1. entries with a `lastmod` before those without;
2. `lastmod` descending (text comparison — the values are ISO-8601 in practice);
3. `priority` descending;
4. document order.

A sitemap emitted alphabetically would otherwise spend a 20-page budget on the first letters.

## Scope

A sitemap URL enters the frontier only when:

- it parses as an absolute URL;
- its origin equals the seed's origin (port included);
- it matches `include_patterns` and not `exclude_patterns`;
- its canonical form has not already been queued.

Order is preserved after sorting; the seed is always first in the frontier, because it is queued
before discovery runs.

## The map answer

`strategy: map` returns `urls[]` in discovery order and no `pages`. Discovery still fetches pages
to read their links, so `crawled` counts the pages read and `total_found` counts discovered URLs.
`sitemap_found` reports whether a sitemap document actually answered.

## Conditional revalidation (crawl)

The `crawl_etags` table (the reference's `003-crawl-etags` schema) stores `etag` and
`last_modified` per URL. During a crawl, when a validator exists and `force_refresh` is false:

1. the request carries `If-None-Match` and/or `If-Modified-Since`;
2. a `304` reuses the stored page (`url_cache`), including its markdown and links;
3. a `304` with no stored copy falls back to one unconditional read, because a validator can
   outlive the row it described;
4. a `304` is **never** written over the stored page — it carries no new content;
5. a `200` carrying a validator replaces the stored row.

`force_refresh: true` never sends a validator: the caller asked for the page.

This is a **recorded divergence from the reference**, whose own migration notes that its router
does not expose conditional headers and therefore does full GETs. The reference's table is
content-hash-aware only; this build revalidates for real.

## Acceptance

| pin | means |
|---|---|
| a urlset yields URLs, lastmod and priority; a block without a loc is dropped | parsing |
| an index yields child sitemaps and is not read as URLs | root decides |
| an HTML error page is `Empty`, not an error | tolerance |
| fresh pages sort first, then priority, then document order | ordering |
| robots sitemaps win and the probe is added once | candidates |
| a sitemap URL on another origin is not queued | scope |
| a sitemap crawl reads the pages it discovered | integration |
| a map crawl answers URLs and no bodies | integration |
| `auto` falls back to links when no sitemap answers | integration |
| a second crawl sends the stored ETag and reuses the 304 copy | integration |
| a forced re-read sends no validator | integration |
