# Extract modes

One page in, structured data out. Three shapes are implemented — `metadata`, `selector`, `tables` —
and three are not, and say so.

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

## 5. The modes that are refused

`schema`, `structured` and `brand` are recognised and refused **by name**, each with a sentence
naming what it needs and which modes do work. `data` is `{}` and `error` carries the sentence.

A `schema` request answered with metadata would be the worst outcome available: a caller parsing the
result against its own schema would get a document that validates nowhere and says nothing about why.

## 6. A token budget

`max_tokens_out` cuts `data` after the mode has produced it, shape-aware:

- an array of tables loses trailing `rows` (headers are never dropped);
- an array of selector matches loses trailing matches;
- a single selector string is truncated at a token boundary;
- a metadata object loses trailing `jsonld` (and then `keywords`) entries.

When anything was cut the response carries `truncated: true` and a one-line `warnings` entry. A
shape with nothing droppable still reports the cut, because the caller's budget was not met; the
data is left intact rather than mangled. Neither field is present on an unbudgeted call.

## 7. How to check an implementation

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
