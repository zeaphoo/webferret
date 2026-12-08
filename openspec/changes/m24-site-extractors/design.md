# Design — site extractors

## A layer, not a tool

The reference's extractors sit in its body pipeline: they run first, and a hit short-circuits the
generic pass. The same position in this build is `extract::extract`, which every reader shares
(`fetch`, `extract`, `crawl`, `page_read`). Putting the layer there means one implementation and one
contract, and no caller can opt out by accident.

`extract mode=site` is the *reporting* surface for the same code, not a second implementation: it
calls `site::extract` and turns the record into `data`.

## Host, path and markup must agree

Exact host for single-site shapes, exact-or-subdomain on the parsed host for networks, an explicit
storefront list for Amazon, markup only for the generators. A substring test over the URL is never
used: `github.com.example` is a different site, and `notgithub.com` is a phishing site.

Markup has to agree because a host can serve a login wall, a challenge page, or a redesign. A
disagreement is a **miss**, which leaves the page on the generic path — the honest answer for a page
this build does not understand.

## A block is not a miss

Reddit and Amazon answer a throttled client with a small page and a 200. Summarising it produces a
confident answer about nothing. Block detection is a short phrase list scanned against the top of the
body (block pages are banners; scanning megabytes is waste) and yields `Blocked`, which
`mode=site` reports as an error sentence naming the site. The body pipeline still falls through to
readability — a fetch has to return something — but `extractor` stays absent, so no caller can
mistake the result for the site's shape.

## Ordering

`github` before the documentation profiles, because a project's docs can be any generator and GitHub's
shapes are path-scoped (a non-matching `github.com` page declines and falls through). `reddit`,
`youtube` and `amazon` last: their hosts are unique, so order cannot change behaviour, and putting
them last documents that they are the most likely to refuse.

## Markdown conventions

One renderer (`extract::render_markdown`) folds both paths' output, so a site page and a generic page
produce the same dialect: `# title`, one metadata line, `## Comments`, fenced code with its language.
Two renderers would mean two dialects of one tool.

## Why the structured record is small

`record` carries what the page *is* — state, labels, votes, chapters — not a re-serialisation of the
prose. The prose is already `fetch.markdown`. Duplicating it would double the payload and create two
answers that can disagree after a budget cut.

## Caption URLs are filtered

`baseUrl` comes from page-controlled JSON and is handed to a caller that may fetch it. Only `https` on
`youtube.com`/`googlevideo.com` is emitted; a `file://` or attacker-hosted value is dropped. This is
the same reasoning as the SSRF guard, applied to data rather than to a request.

## Divergence

The reference fetches a raw GitHub file when the blob payload is missing, and reports comment depth
for Reddit. This build does neither: no second request, no nested comments. Both are recorded as
boundaries in `docs/spec/site-extractors.md` rather than left to be discovered.
