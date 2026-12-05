# crawl/traversal Specification

## Purpose
How a crawl stays bounded and welcome: depth, page count and origin limits, one canonical spelling per page, robots.txt honoured with its crawl delay, and the link edges that make the traversal auditable.

## Requirements

### Requirement: A crawl is bounded by depth, page count and origin

A crawl SHALL visit at most `max_pages` pages, SHALL not follow a link more than
`max_depth` levels from the seed, and SHALL NOT leave the seed's origin.

#### Scenario: depth zero is the seed alone
- **WHEN** `max_depth` is 0
- **THEN** only the seed page is fetched
- **AND** its links are reported when asked for, but not followed

#### Scenario: another origin is not crawled
- **WHEN** a page links to a different host
- **THEN** that link does not enter the frontier
- **AND** it still appears in `links` when link edges were asked for

#### Scenario: the page bound stops the crawl
- **WHEN** more pages are discovered than `max_pages` allows
- **THEN** the crawl stops at the bound
- **AND** `total_found` reports what was discovered while `crawled` reports what was read

### Requirement: Pages are deduplicated by a canonical form

A page reached under two spellings SHALL be visited once, and the emitted URL SHALL be
canonical: no fragment, and no trailing slash.

#### Scenario: a fragment is never a second page
- **WHEN** a page links to `/docs` and `/docs#section`
- **THEN** one page is fetched

#### Scenario: the seed is emitted once
- **WHEN** the seed is `https://x.com/` and a link points at `https://x.com`
- **THEN** `pages` contains one entry for it

### Requirement: robots.txt is honoured by default

Unless configured otherwise, a crawl SHALL fetch the seed origin's `robots.txt` and SHALL
NOT fetch a path it disallows. The longest matching rule SHALL win, and `Allow` SHALL win a
tie. A `Crawl-delay` SHALL be honoured as a per-host minimum interval.

#### Scenario: a disallowed path is not fetched
- **WHEN** robots.txt says `Disallow: /private` and a page links there
- **THEN** that path is not fetched
- **AND** the crawl continues

#### Scenario: a longer allow overrides a shorter disallow
- **WHEN** robots.txt says `Disallow: /docs` and `Allow: /docs/public`
- **THEN** `/docs/public/x` is fetchable and `/docs/x` is not

#### Scenario: no robots.txt means everything is allowed
- **WHEN** the origin serves no robots.txt
- **THEN** no path is refused on that basis

### Requirement: Link edges are reported when asked for

When the caller asks for links, a crawl SHALL report each followed-or-discovered edge as
`from` and `to`, with both URLs canonical.

#### Scenario: an outbound link is an edge
- **WHEN** a crawled page links to another URL
- **THEN** an edge from the page's URL to the target's URL is reported

### Requirement: An unimplemented strategy names itself

A strategy this build does not implement SHALL return no pages and a message naming it and
the strategies that work.

#### Scenario: asking for a sitemap crawl
- **WHEN** a caller asks for `strategy: sitemap`
- **THEN** the response carries a notice naming `sitemap` as unimplemented
- **AND** names `bfs` and `dfs` as available
