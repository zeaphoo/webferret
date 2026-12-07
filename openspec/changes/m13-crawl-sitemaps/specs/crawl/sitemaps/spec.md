# Spec Delta — crawl/sitemaps

## Purpose

Sitemap discovery, parsing, ordering and the URL-only `map` answer.

## ADDED Requirements

### Requirement: Sitemaps are discovered from robots and the conventional probe

A crawl with `strategy: sitemap|map|auto` SHALL read `Sitemap:` lines from `robots.txt` and SHALL
also probe `<origin>/sitemap.xml` once. Discovery SHALL be bounded in time, documents and accepted
URLs.

#### Scenario: No sitemap answers
- **WHEN** robots lists no sitemap and the probe is a 404 or an HTML page
- **THEN** discovery returns nothing
- **AND** the crawl still runs from its seed

#### Scenario: An index is followed one level
- **WHEN** the sitemap is a `<sitemapindex>` naming child sitemaps
- **THEN** each child is fetched once and its URLs contribute

### Requirement: Entries are ordered freshest first

Before the page budget is applied, sitemap entries SHALL be ordered by `lastmod` descending, then
`priority` descending, then document order.

#### Scenario: An alphabetical sitemap
- **WHEN** every entry has a `lastmod`
- **THEN** the newest entry is queued first

### Requirement: A sitemap URL is still subject to scope and patterns

A sitemap URL SHALL be queued only when it is same-origin with the seed and passes the caller's
include/exclude patterns.

#### Scenario: A CDN URL in the sitemap
- **WHEN** an entry's origin differs from the seed's
- **THEN** it is not queued

### Requirement: `map` answers URLs and no bodies

A `strategy: map` crawl SHALL return `urls[]` in discovery order, SHALL return no `pages`, and
SHALL report whether a sitemap answered in `sitemap_found`.

#### Scenario: A map over a sitemapped site
- **WHEN** the sitemap lists pages and the pages link to each other
- **THEN** `urls` contains the seed, the sitemap entries and the discovered links
- **AND** `pages` is empty
