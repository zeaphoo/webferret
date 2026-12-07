# Spec Delta

## Purpose

Turn a live site into a self-contained, script-free mirror on disk: a browsable folder whose pages
render without JavaScript and whose stylesheets, images and fonts resolve locally.

## ADDED Requirements

### Requirement: A clone writes a mirror under a host-named root

A clone SHALL write its output under `<out>/<seed-host>/` and SHALL keep crawl state inside a
reserved directory under that root. The reserved directory name SHALL be configurable and SHALL NOT
be a path the crawl treats as a page.

#### Scenario: The mirror lands under the seed host

- **WHEN** a clone of `https://example.com/docs` runs with `--out /tmp/m`
- **THEN** pages are written under `/tmp/m/example.com/`
- **AND** the resume state is written inside the reserved directory there

#### Scenario: A repeated clone reuses the same root

- **WHEN** two clones of the same seed host run with the same `--out`
- **THEN** both write into the same `<out>/<host>/` tree

### Requirement: A clone is bounded and polite

A clone SHALL honour `robots.txt`, SHALL apply a per-host crawl delay, SHALL stop at the configured
depth and page bounds, and SHALL NOT crawl a host outside the seed's scope. A sitemap MAY seed the
frontier when enabled.

#### Scenario: A robots-disallowed page is not fetched

- **WHEN** `robots.txt` disallows a linked path
- **THEN** that page is not rendered
- **AND** the crawl continues and reports it as skipped

#### Scenario: The page bound stops the crawl

- **WHEN** more in-scope pages are discovered than `--max-pages` allows
- **THEN** no further page is queued once the bound is reached
- **AND** the final summary reports the count actually written

#### Scenario: An off-site link is not followed

- **WHEN** a page links to a different host
- **THEN** that link is not queued as a page
- **AND** the saved page keeps the link pointing at its live URL

### Requirement: A saved page runs no code

Every saved page SHALL have script elements, event-handler attributes, `javascript:` URLs,
meta-refresh navigation, and dead script preloads removed before it is written. A document
`<base href>` SHALL be removed after references have been resolved against it.

#### Scenario: A script tag is gone

- **WHEN** a rendered page contains `<script>` elements
- **THEN** the saved HTML contains no script element
- **AND** no inline event handler remains

#### Scenario: A javascript: link is neutralised

- **WHEN** a link's `href` is a `javascript:` URL
- **THEN** the saved attribute is a harmless placeholder, not executable code

#### Scenario: A meta refresh is removed

- **WHEN** a page carries a `meta http-equiv="refresh"` element
- **THEN** the saved page does not navigate away on load

### Requirement: Page and asset references are rewritten to local paths

A clone SHALL rewrite in-scope page links, stylesheet links, images, fonts, media and inline CSS
references to relative paths inside the mirror. A reference that the asset policy leaves remote
SHALL remain an absolute URL.

#### Scenario: An in-scope link points at the local page

- **WHEN** a page links to another page on the seed host
- **THEN** the saved `href` is a relative path that resolves inside the mirror

#### Scenario: A localised image resolves from a nested page

- **WHEN** a page at `/docs/guide` references `/img/logo.png`
- **THEN** the saved `src` resolves to the asset's local file from `/docs/guide`

#### Scenario: A remote asset stays remote

- **WHEN** an asset is refused by policy
- **THEN** the saved reference is still its absolute live URL
- **AND** the page reports no broken local link for it

### Requirement: Assets are localised by a stated policy

A clone SHALL download an asset only when its host shares the seed's registrable domain, its
extension is not in the skip set, and its size is under the configured cap. A refused asset SHALL be
left on the live web rather than written truncated. CSS downloaded as an asset SHALL have its
`url()` and `@import` references rewritten by the same policy.

#### Scenario: A third-party asset is not downloaded

- **WHEN** a page references an image on an unrelated domain
- **THEN** no local copy is written
- **AND** the page keeps the absolute URL

#### Scenario: An oversized asset is skipped, not truncated

- **WHEN** an asset exceeds `--max-asset-mb`
- **THEN** no partial file is written
- **AND** the summary counts it as skipped

#### Scenario: CSS references follow the asset policy

- **WHEN** a localised stylesheet references a font on the seed's domain
- **THEN** that font is queued for download
- **AND** the saved stylesheet points at its local path

### Requirement: URL-to-path mapping is deterministic and collision-safe

The mapping from a canonical URL to a mirror path SHALL be a pure function. A directory index and
its bare directory SHALL map to one page, a query string SHALL be folded into a collision-resistant
suffix, assets SHALL live under the reserved directory, and a subdomain page SHALL not collide with
the seed host's tree. A mapped path SHALL never escape the mirror root.

#### Scenario: A directory and its index are one page

- **WHEN** the crawl meets `/docs/` and `/docs/index.html`
- **THEN** both map to the same output file
- **AND** the page is fetched only once

#### Scenario: Query variants get distinct files

- **WHEN** two URLs differ only by their query string
- **THEN** each maps to its own file
- **AND** neither overwrites the other

#### Scenario: A hostile path cannot escape

- **WHEN** a URL path contains `..` segments
- **THEN** the written path stays inside the mirror root

### Requirement: Duplicate work is suppressed

A page SHALL be identified by the file it writes, and an asset by its local path, so the same
resource reached under two schemes or spellings is processed once. Identical page bytes SHALL be
stored once where the filesystem supports hard links.

#### Scenario: http and https are one page

- **WHEN** the same path is discovered over `http` and `https`
- **THEN** it is rendered once

#### Scenario: Identical pages share storage

- **WHEN** two pages render to identical bytes
- **THEN** the second file is a hard link to the first
- **AND** if linking fails the bytes are written normally

### Requirement: A clone can resume, refresh or start clean

A clone SHALL persist its visited set and unfinished frontier so an interrupted run can continue.
`--refresh` SHALL re-render in place without deleting the mirror, and `--force` SHALL delete the
host's mirror first.

#### Scenario: An interrupted clone continues

- **WHEN** a clone is interrupted after writing some pages
- **THEN** a later run with the same arguments skips the pages already written
- **AND** queues the pages that were left unfinished

#### Scenario: Refresh overwrites in place

- **WHEN** a clone runs with `--refresh`
- **THEN** previously written pages are rendered and overwritten
- **AND** unrelated mirror files are left alone

### Requirement: A clone reports what happened

A clone SHALL write progress and failures to stderr, SHALL leave stdout unused, and SHALL finish with
a summary naming the output directory, pages written, assets downloaded, assets skipped, and errors.
A failed page or asset SHALL NOT abort the run.

#### Scenario: A broken asset does not fail the clone

- **WHEN** one asset returns HTTP 404
- **THEN** the page is still written
- **AND** the error is counted and named in the summary

#### Scenario: A clone without a browser refuses before writing

- **WHEN** no managed browser is installed
- **THEN** the command fails with the browser-unavailable code
- **AND** the hint names `ferret browser install`
- **AND** no partial mirror is presented as complete
