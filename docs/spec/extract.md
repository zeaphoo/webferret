# Extraction: one body, five outputs

A fetched page is turned into: a title, a markdown body, metadata, a link list, an image list — plus
three numbers derived from those (a content hash, a prose length, and a thin-page flag). All of them
come from one HTML body and must agree about what the page said.

## The pipeline, and how many parses it takes

A **site extractor** is tried before any of the parses below, and a hit replaces the whole body pass
(the title, the markdown, and the region links and images come from). It is specified in
[`site-extractors.md`](site-extractors.md); when it declines, the pipeline below runs unchanged.

Three parses, and it is worth being exact about why, because "one parse" is the kind of claim that
reads well and is false:

1. **The document**, for the title, the metadata, the images, the shell marker, and the fallback
   body.
2. **Inside the readability pass**, which parses the body again because that is its input.
3. **The extracted article**, because readability hands back *HTML*, and the links a caller may
   follow are the ones inside the article — so that HTML is parsed to be read.

The third parse is not redundant: the capture is what says the link list comes from the article
rather than the document. A Rust Book chapter reports eleven links, beginning with an in-page
anchor inside the prose; collecting from the whole document gave twenty-seven and led a crawl to
`/about` instead of the chapter's own "previous" link. The second is the extraction library's
business. What matters is that the *markdown* is rendered from the readability output and not from
the document.

## The markdown

Readability narrows to the article. When it finds nothing, the fallback is the **body**, never the
document: rendering the document makes `<title>` the entire body of a shell page, which then reads as
"some content" and hides the fact that nothing rendered.

Blank-line runs are collapsed to one, trailing whitespace is stripped from each line, and the result
is trimmed. The readability and conversion stacks are not the reference's, so the prose is not
comparable; the structure is.

`content_hash` is SHA-256 of the markdown, so change detection never compares prose. `text_length` is
the sum of the markdown's word lengths — an approximation used only to judge whether a page rendered.

## The thin-page flag

A page is **thin** when its prose is short **and** it carries a JavaScript mount point. Both halves
matter:

- A marketing page has many scripts and no mount point: escalating it to a browser wastes a whole
  tier.
- A link directory is short and mostly link markup, but has no mount point: it is a real page a
  caller can use.

The mount point is read from the parsed DOM — an element with one of the framework ids (`root`,
`app`, `__next`, `svelte`), or one of the framework attributes (`data-reactroot`, `ng-version`,
`data-server-rendered`) — plus two script globals whose presence only appears in script text
(`__NEXT_DATA__`, `window.__NUXT__`). It is not a substring search over the raw HTML: `id="root"`
inside a code sample is not a mount point.

## Metadata

Every field is optional, and absent means **omitted**, not null. Each is the first of its fallback
chain that has a non-blank value:

| field | chain |
|---|---|
| `description` | `meta[name=description]` → `meta[property=og:description]` |
| `author` | `meta[name=author]` → `meta[property=article:author]` |
| `date` | `meta[property=article:published_time]` → `meta[name=date]` → `meta[itemprop=datePublished]` |
| `language` | `<html lang>` → `meta[http-equiv=content-language]` |
| `og_image` | `meta[property=og:image]`, made absolute |
| `og_type` | `meta[property=og:type]` |
| `canonical_url` | `link[rel=canonical]`, made absolute |

A `meta` element is matched on its attribute **value** with single quotes, so `content` may hold
anything. Shared or blank content is treated as absent, consistent with every other missing value.

`title` prefers `og:title`, then `<title>`, then the first `<h1>`. The title appears both at the top
level and inside `metadata` — the same string, computed once.

## Links and images

Both are made absolute against the page URL, and both keep only `http:` and `https:` targets.

**Links** are kept in **document order**, de-duplicated, and capped at 200. Order is not cosmetic: a
crawler that visits a sorted list visits a different site. An in-page anchor (`#listing-4-1`) is a
link — it absolutises onto its own page — and dropping it changed a captured count from eleven to ten.
`javascript:` and empty hrefs are dropped. If the article yielded no links at all, the document's
links are used instead, because none is worse than some.

**Images** are kept in **document order**, de-duplicated, and capped at 100. `data:` URIs are
dropped. Document order is pinned by a capture: a page whose images begin with `page-special-file`,
then `layout-special-file`, then two `blog-` files is evidence of document order and not of
alphabetical order.

Resolution rules for both: an absolute `http(s)` reference is kept as written; a
protocol-relative `//host/path` becomes `https:`; anything else is joined onto the page URL, and an
unjoinable reference is kept as it was.

## Not covered

- **Prose comparison.** A different extraction stack produces different markdown from the same page.
  Shape is contract; the extracted text is not compared byte for byte.
- **The caps.** The reference caps neither array; this build does, so a page with 475 links reports
  200.
- **Site shapes.** A fetch of a GitHub, Stack Exchange, documentation, Reddit, YouTube or Amazon page
  may be read by a site extractor rather than readability. `extractor` names which pass ran; absent
  means the generic one, or that a known site declined.

## Acceptance

| pin | means |
|---|---|
| a readable article yields non-empty markdown containing its own words | the pipeline |
| relative links and images become absolute; every link starts with `http` | resolution |
| metadata is read from the head, with `og:image` absolutised | the chains |
| the hash follows the markdown and changes with it (64 hex characters) | the hash |
| a page with no prose yields empty markdown and still succeeds | no error for a shell |
| `#top` absolutises and `javascript:void(0)` is dropped, in document order | link rules |
| `data:` images are skipped | image rules |
| 250 links are capped at 200 | the cap |
| an app shell is thin, and its `<title>` does not leak into the markdown | both halves of the flag |
| a page of prose is not thin | the flag's second half |
| a link directory with 30 links is not thin, having no mount point | the flag's first half |
| a 200-link nav beside 40 paragraphs still yields the article body | readability |
