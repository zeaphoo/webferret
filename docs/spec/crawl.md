# `crawl`: traversal, politeness and revalidation

The behaviour behind `crates/ferret-fetch/src/crawl.rs`. A crawl is one origin, a bounded frontier,
and polite request pacing. Sitemap discovery is specified in [`sitemaps.md`](sitemaps.md); robots
matching in [`robots.md`](robots.md).

## Strategies

| strategy | seeds | answer |
|---|---|---|
| `bfs` (default) | the seed URL | `pages[]` |
| `dfs` | the seed URL | `pages[]` |
| `sitemap` | the seed, then the site's sitemaps | `pages[]` |
| `map` | the seed, then the site's sitemaps | `urls[]` only |
| `auto` | sitemaps when they answer, links otherwise | `pages[]` |

Depth is measured from every seed, so a sitemap URL is depth 0 and its links are depth 1. The seed
URL is always queued first. `map` still reads pages to discover links; it just does not return
their bodies.

## The wave loop

Pages are processed in waves of at most `crawl_concurrency`:

1. pop up to N frontier entries, skipping already-visited URLs and robots-disallowed paths;
2. stop the wave at `max_pages` counted in **requests started**, so concurrency cannot overshoot;
3. await the wave together;
4. process each outcome: push the page (unless `map`), then queue its same-origin links.

A failed page is logged and skipped; the wave continues. A page that redirects is emitted under its
final URL, while `visited` keeps the enqueued spelling.

## Politeness

Two knobs, both from configuration and overridable per process:

| knob | default | meaning |
|---|---|---|
| `crawl_delay_ms` | 500 | minimum gap between request **starts** to the origin |
| `crawl_concurrency` | 2 | requests in flight at once |

A `Crawl-delay` in `robots.txt` raises the delay; it never lowers it. The gate is one mutex per
crawl (one origin, by construction): a request claims its start slot inside the lock and releases it
before the network call, so responses overlap while starts stay spaced.

## Bounds and dedup

- `max_pages` counts started requests, including pages that fail.
- `max_depth` stops link following, not page reading.
- Canonical identity (`canonical_for_crawl`) drops the fragment and a trailing slash; the emitted
  form (`canonical_for_output`) drops the root slash too.
- `include_patterns` / `exclude_patterns` are regexes; an unparseable pattern matches nothing and so
  excludes nothing.
- `total_found` is everything queued; `crawled` is everything read successfully.

## Conditional revalidation

Specified in [`sitemaps.md`](sitemaps.md#conditional-revalidation-crawl). The two rules that matter
outside that table:

- a `304` is not a page and is never stored as one;
- `force_refresh` disables validators and re-reads the page.

## Not covered

- **Cross-origin crawling.** The frontier never leaves the seed's origin; outbound links are only
  reported as edges.
- **JavaScript rendering.** A crawl reads with `render: false`; a shell is reported as a shell, not
  rendered by a browser tier.
- **Sitemap `lastmod` parsing.** It is compared as text, not as a date.
- **Sitemap recurrence.** An index is followed one level; sitemap-of-sitemap nesting deeper than
  that is ignored.
