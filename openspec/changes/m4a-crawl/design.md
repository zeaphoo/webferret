# Design

## D1 — politeness is not a later feature

A crawler that ignores robots.txt is not an incomplete crawler, it is a rude one. The
reference makes this a config flag (`RESPECT_ROBOTS_TXT`, default true), and the port keeps
the flag and the default.

The parser is 78 lines and its precedence rule is the interesting part:

- only `User-agent: *` blocks are honoured (the reference does not match its own product
  token), which means a site that lists `Disallow: /` under a named agent and nothing under
  `*` is crawled. That is the reference's behaviour, kept rather than improved, because
  improving it would make the two disagree about which pages exist.
- the **longest** matching rule wins, and `Allow` wins a tie. So `Disallow: /docs` plus
  `Allow: /docs/public` permits the second and forbids the first.

`Crawl-delay` is honoured as a per-host minimum interval. It is the one robots directive
that, ignored, gets a crawler blocked rather than merely disliked.

## D2 — two canonical forms, because one is not enough

The reference has three functions and they are not redundant:

| function | keeps | used for |
|---|---|---|
| `stripFragment` | everything else | the URL a page is emitted under |
| `canonicalForCrawl` | a root slash | the visited set: `/docs` and `/docs/` are one page |
| `canonicalForOutput` | no root slash | the emitted `url`: `https://x.com` and `https://x.com/` are one page |

Using one for both jobs gives either a crawler that revisits `/` under two spellings or
output where the seed appears twice in `pages[]`. Both are ported, and the difference is
tested.

## D3 — same-origin only, and that includes the seed's port

A crawl that wanders to another origin is a crawl of the web, not of a site, and `max_pages`
stops meaning anything. Every discovered link is filtered to the seed's origin before it
enters the frontier, which is what makes the capture's `example.com` crawl report
`total_found: 1` — its only outbound link is to `iana.org`.

## D4 — the frontier order is the whole difference between BFS and DFS

Both strategies run the same loop; BFS pops from the front of the frontier and DFS from the
back. Writing them separately would duplicate the bounds, the dedup and the robots check —
three places to disagree with itself.

`strategy` values the port does not implement (`sitemap`, `map`, `auto`) are recognised and
refused with a notice naming the ones that work, on the same reasoning as `extract`'s
unimplemented modes.

## D5 — what the comparison can and cannot claim

The capture's pages carry `evidence[]`: the reference cites the sentences a query would
have matched. This port has no evidence builder — that is `m5`'s reranking work — so a
byte-for-byte comparison of `pages[]` would fail on a field we know is missing.

The test therefore compares `url`, `title`, `depth`, `markdown` length, `total_found`,
`crawled` and the `links` edges, and **prints** the fields it excluded with the reason. An
excluded field named in the output is a gap; an excluded field silently dropped is a lie.

## D6 — the SSRF gap is recorded, not fixed here

The reference rejects private addresses at the fetch layer (`guardFetchUrl`) because its
REST server is public. This port has no server yet; its crawl is same-origin with a caller
who chose the seed. The guard is deferred to `m7` where a public endpoint makes it
load-bearing, and it is written down here so that "the port has no SSRF guard" is a known
state rather than a discovery during a security review.

## D7 — the comparison failed first, and the cause was in another module

The first run of `crawl_parity` disagreed on four of five fixtures. The crawler was doing
what it was told; the input was wrong. `fetch`'s `links` had two defects the capture could
have shown all along if anyone had compared link lists:

1. **Sorted, not in document order.** They lived in a `BTreeSet`, so they came out
   alphabetical. For `max_pages = 3` that is not a cosmetic difference: the reference
   followed a docs page's "previous chapter" link and this port followed `/about`, because
   `about` sorts first. The discovered set is the same; the *visited* set is not.
2. **In-page anchors were dropped.** `#listing-4-1` absolutises to a URL on the same page
   and the reference reports it. Dropping them changed a captured count from 11 to 10.

Both are fixed. The captured keep-rate for a Rust Book chapter went from "a different set
of 10" to **every one of the reference's 11, plus 11 more** — the extras being the page's
own table of contents, which this port's extraction keeps and the reference's does not.

That last difference is real and is not fixable here: it is a readability difference, and
it means this port discovers more links per page than the reference. A crawl therefore
visits more pages for the same `max_pages`. `crawl_parity` states the seed and the
captured-subset claims and *prints* the count difference with its cause, rather than
loosening the assertion — the alternative, an assertion that passes either way, would be
the thing this project keeps refusing to do.

## Risks

| risk | mitigation |
|---|---|
| a crawl is slow and the caller waits | `max_pages` and `max_depth` are bounded, and the per-page fetch budgets already exist |
| a site's robots.txt forbids everything and the crawl returns nothing | that is the correct answer; `total_found` and `crawled` say so rather than an error |
| honoruing `Crawl-delay` makes a 20-page crawl take minutes | the delay caps at the configured per-host rest, and `max_pages` is the caller's to lower |
| the capture's evidence gap is mistaken for a bug | D5 and the test's printed exclusions |
