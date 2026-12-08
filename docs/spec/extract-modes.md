# Extract modes

One page in, structured data out. Seven modes are implemented — `metadata`, `selector`, `tables`,
`structured`, `brand`, `site`, and `schema` with a known shape — and one spelling is refused, and says
so: `schema` with a caller-supplied JSON Schema.

Every deterministic mode is heuristic. No mode in this build calls a model, fetches a logo to sample
its palette, or invents a field to fill a shape: a field with no source is absent.

Every rule below is pinned by the eight captures in `testdata/snapshots/extract/`: three metadata runs,
three table runs (one of which found tables, two of which found none) and two selector runs.

## 1. The envelope

```
{ data, source_url, mode, response_time_ms, error? }
```

* `data` is a union of five shapes chosen by the sibling `mode`. There is **no discriminator inside
  it**, so a typed reader must branch on `mode` and cannot infer the shape from `data` alone.
* `source_url` is the URL the page was actually read from, not the one requested — a redirect means
  the former is where the content lives.
* `error` is present only when the mode could not answer. Its `data` is then `{}`, not `null`: an
  empty object keeps the field's type stable for a caller that reads `data` before reading `error`.

## 2. `metadata`

An object of nine optional fields. Absent means absent — **no key at all**, not `null` — because a
caller distinguishing "this page has no author" from "this page has an empty author" is worse off
with `null` than with no key.

| field | source, in order of preference |
|---|---|
| `title` | `<title>` text |
| `description` | `meta[name=description]`, `og:description`, `twitter:description` |
| `author` | `meta[name=author]` |
| `date` | `meta[name=date]`, `article:published_time` |
| `keywords` | `meta[name=keywords]`, split on commas, each trimmed, empties dropped |
| `og_image` | `og:image`, `og:image:secure_url`, `twitter:image`, `twitter:image:src` |
| `og_type` | `og:type`, `twitter:card` |
| `canonical_url` | `link[rel="canonical"]`'s `href` |
| `jsonld` | every JSON-LD block on the page |

A `meta` element is matched on either `name` or `property`: both spellings are in the wild for the
same key, and a page using the "wrong" one is not a page without metadata.

The fallback chains are not cosmetic. A page that ships only `twitter:image` has an image, and a
metadata reader that knows only `og:image` reports none.

### JSON-LD

Every `<script type="application/ld+json">` is parsed and **flattened**:

* a top-level array contributes each of its elements;
* an object with an `@graph` key contributes the graph's elements;
* anything else contributes itself;
* a block that is not valid JSON is **skipped**, and the other blocks still contribute. Pages in the
  wild carry broken JSON-LD; losing the good blocks because of one bad one is the wrong trade.

`jsonld` is omitted when the page has no blocks, rather than an empty array, for the same reason as
the other fields.

## 3. `selector`

`data` is a **string when exactly one element matched**, and an array of strings otherwise. This is
the one place where the payload's type depends on the page rather than on the request, and it is
deliberate: the common case — grab one heading, one price — should not require indexing into an
array.

* Text is the element's text content, trimmed.
* `multiple: false` keeps only the first match; `multiple: true` keeps every match, including zero.
* An unparseable CSS selector is an **error with `data: {}`**, not an empty result: a caller whose
  selector is malformed needs to know that, and "no matches" would send them looking at the page.

## 4. `tables`

`data` is an array of `{caption?, headers[], rows[]}`, where `rows` are objects keyed by header.

A finding of no tables is `data: {}` plus `error: "No tables found on page"` — **not** an empty array.
The captures x04 and x06 pin this, and it matters: an empty array reads as "this page has no tables",
which a caller can distinguish from a failure only by reading `error`, while `{}` reads as "this mode
has nothing to say".

### Which tables count

A `<table>` is **skipped** when:

* its `role` is `navigation` or `presentation`; or
* any of its class tokens is a known chrome class (`navbox`, `infobox`, `sidebar`, `metadata`,
  `sistersitebox`, `mw-collapsible`, …).

The chrome test exists because extracting tables from a wiki page otherwise returns the navigation
box's cells — "Cite this page | Wikidata item" — instead of the article's real tables.

### Headers

In order:

1. `thead th` cells;
2. a first row of `th` cells;
3. synthesised `col_1 … col_N`, where N is the first row's direct cell count.

Branch 3 is why a table with no header row still produces keyed rows instead of nothing.

### Rows

Only this table's own `<tr>`s. A `tr` whose **nearest enclosing table** is not this one belongs to a
nested table and is read on that table's own pass. The rule is "first enclosing table decides", not
"any table ancestor other than mine": the latter classifies a nested table's own rows as nested and
drops the nested grid entirely.

A cell's text never descends into a cell's own nested table when counting columns — otherwise a
card layout's wrapper cell would contribute the inner table's whole text as one value.

### The layout-table defences

Three shapes are rejected, each because it produces structured-looking output that is not data:

* **Single-column run-on.** A table with one header whose cells hold more than 120 characters each is
  a layout wrapper around prose.
* **Row that only wraps a table.** A row whose every cell contains a nested table and whose text
  outside that table is negligible exists to position the nested table, which gets its own pass.
  Keeping the wrapper would emit the same content twice — once flattened, once structured.
* **All-empty rows.** A parent layout table wrapping a real one yields a header-only table. That is
  rejected when every row is empty.

The first of these is a deliberate simplification: the reference *salvages* such a table as list rows
using rank ordinals, interleaved listings and sparse-grid heuristics. Those are a separate body of
work, and a half-port would emit tables that look structured and are not. This build skips the table
instead, and says so here rather than silently differing.

## 5. `structured`

Everything schema-free the page offers, in one object:

| key | value |
|---|---|
| `tables` | exactly the `tables` mode's array |
| `definitions` | `{term, description}` from `<dl>`; several `<dd>` values under one `<dt>` are joined |
| `jsonld` | every flattened JSON-LD block, as in `metadata` |
| `chart_hints` | `{title?, aria_label?, figcaption?, type_hint}` from `<svg>` and `<figure>` |
| `key_value_pairs` | `{key, value, source}` where source is `microdata`, `data-attr`, `comparison-grid` or `text-pattern` |

Every list is capped at 200 items and every value at 400 characters. `type_hint` is `diagram` when
the hint text mentions a flow, `chart` when it mentions a chart/graph/plot, and `graph` otherwise.

`key_value_pairs` sources, in order: `[itemprop]` (content attribute, else text); explicit
`[data-label][data-value]` / `[data-key][data-value]`; a row whose label/value children are
class-named; and a `Key: Value` line in an `<li>` or `<p>`. Pairs are deduplicated by
key-and-value, case-insensitively.

## 6. `brand`

A page's identity: name, tagline, description, marks, colours, fonts and social links.

| field | source, in order |
|---|---|
| `name` | JSON-LD Organization/Corporation/LocalBusiness/Brand/WebSite `name`, `og:site_name`, a logo image's `alt` |
| `tagline` | `og:title` when it differs from `name` |
| `description` | JSON-LD `description`/`slogan`, then `og:description`, `twitter:description`, `description` |
| `logo_url` | JSON-LD `logo`/`image`, `og:logo`/`twitter:logo`, a header/`logo`-classed image |
| `favicon_url` | the best declared icon (SVG > apple-touch > largest `sizes`), else `<origin>/favicon.ico` |
| `og_image_url` | `og:image`, `og:image:secure_url`, `twitter:image`, `twitter:image:src` |
| `primary_colors` | hex/rgb values assigned to brand-like CSS custom properties (`--brand-primary`, `--color-primary`, `--primary`, `--brand`, `--accent`, `--theme-primary`) |
| `fonts` | `--font-heading*` / `--font-body*` custom properties, then inline heading styles, then a Google Fonts link |
| `social_links` | platform → canonical URL, from anchors and JSON-LD `sameAs` |

`provenance` records where the three provenance-bearing fields came from: `logo` (`json-ld`,
`og:logo`, `heuristic`), `colors` (`css-vars`, `unknown`) and `fonts` (`css-vars`, `inline-style`,
`google-fonts-link`, `unknown`).

Two honesty rules are contract, not style:

* **A favicon never becomes `logo_url`.** They are independent fields and a page that declares only
  a favicon has no logo.
* **No palette extraction.** The reference fetches the logo and runs k-means when CSS colours are
  thin; this build does not make a second request inside `extract`, so `colors` stays `unknown`
  rather than inventing a palette. Named as a divergence.

A page with no brand sources yields an object containing only the conventional `favicon_url`.

## 7. `schema` with a known shape

`mode: schema` plus `named_schema` extracts one of seven known shapes, JSON-LD first and metadata/DOM
second:

| shape | fields |
|---|---|
| `Article` | `title`, `body`, `url`; `author`, `date`, `description`, `language` |
| `Recipe` | `name`, `ingredients[]`, `instructions[]`; `description`, `totalTime`, `prepTime`, `cookTime`, `recipeYield`, `author`, `date` |
| `Product` | `name`; `description`, `brand`, `price{amount,currency}`, `sku`, `rating{value,count}`, `image` |
| `CodeSnippet` | `code`, `url`; `language`, `filename`, `description` |
| `Paper` | `title`, `authors[]`, `abstract`; `publishedDate`, `doi`, `arxivId` |
| `EventListing` | `name`, `startDate`, `url`; `endDate`, `location`, `description` |
| `JobPosting` | `title`; `hiringOrganization`, `jobLocation`, `datePosted`, `validThrough`, `employmentType`, `baseSalary`, `description` |

A shape the page does not have returns `data: {}` with `error: "No <Shape> data found on page"`.
`named_schema` without `mode: schema` is refused, as is an unknown shape name (the refusal lists the
seven). `Product.price` is emitted only when both an amount and a currency are sourced; a rating only
when both its value and count are.

`mode: schema` **without** `named_schema` is the one refused spelling: a caller-supplied JSON Schema
is not implemented, and answering it with a different shape would be worse than refusing.

## 7b. `site`

`data` is `{extractor, title, record}` for the pages this build reads in their own shape: GitHub,
Stack Exchange, documentation (MDN, Docusaurus, MkDocs, Sphinx, GitBook), Reddit, YouTube and Amazon.

`record` is the site's structured answer, not the page re-serialised — the shapes and their fields are
in [`site-extractors.md`](site-extractors.md). `data.title` is the heading the site gave the page; the
prose stays a `fetch` concern, so a caller that wants both asks for both.

Three answers, and the difference is the point:

* a **hit** — the record;
* a **miss** — `data: {}` with `error: "no site extractor matched this page; known sites: …"`, which
  tells the caller to use `fetch` or `mode=structured`;
* a **block** — `data: {}` with `error: "<reason> (site extractor: <name>)"`. A site that refused is
  not a page that did not match, and a caller that retries should not retry the same way.

## 8. A token budget

`max_tokens_out` cuts `data` after the mode has produced it, shape-aware:

- an array of tables loses trailing `rows` (headers are never dropped);
- an array of selector matches loses trailing matches;
- a single selector string is truncated at a token boundary;
- a metadata object loses trailing `jsonld` (and then `keywords`) entries.

When anything was cut the response carries `truncated: true` and a one-line `warnings` entry. A
shape with nothing droppable still reports the cut, because the caller's budget was not met; the
data is left intact rather than mangled. Neither field is present on an unbudgeted call.

## 9. How to check an implementation

Eight captures, each fetched live and compared on `data` byte for byte:

| capture | mode | what it pins |
|---|---|---|
| x01–x03 | metadata | the fallback chains, the absent-key rule, JSON-LD flattening |
| x04, x06 | tables | the "no tables" answer — `{}` plus the error string |
| x05 | tables | chrome skipping, header selection, `col_N` synthesis, nested-table handling |
| x07, x08 | selector | string-versus-array, trimming, first-match |

`cargo test -p ferret-fetch --test extract_snapshot -- --ignored` runs them, and asserts that **eight**
were compared — a fixture whose fetch fails is skipped with a message, and seven of eight would
otherwise read exactly like a pass.
