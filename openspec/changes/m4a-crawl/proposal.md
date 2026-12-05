# `crawl`: a bounded, polite traversal

## Why

`crawl` is the reference's most infrastructure-heavy tool — 1600 lines across ten modules —
and most of that is not extraction or ranking but citizenship: robots.txt, per-domain
crawl delays, sitemaps, conditional requests. The temptation is to ship the traversal and
leave the politeness for later, which would mean shipping a crawler that hammers hosts that
asked it not to.

So the split is along that line rather than along convenience:

- **BFS and DFS traversal**, depth and page bounds, same-origin restriction, include and
  exclude patterns, canonical-URL dedup, and `extract_links` edges.
- **robots.txt respected by default**, with `Disallow`/`Allow` precedence by longest match
  and `Crawl-delay` honoured per host.
- **Not ported**: sitemaps (`strategy: sitemap|map|auto`), conditional requests (ETags),
  per-page evidence, token budgets, and the vector index. Each says so.

Five captures came first, as with `extract`: the contract for a multi-page answer is not
something to guess at.

## What changes

- **`crawl` joins the contract pipeline** as the fourth tool: `contracts/fields.md` gains a
  section, the shape check covers 84 captures.
- **The traversal**: a frontier per strategy, `max_depth` (default 2) and `max_pages`
  (default 20), same-origin only, fragments stripped for dedup, and the reference's two
  canonicalisation forms — one for the visited set (keeps a root slash) and one for output
  (drops it, because `https://x.com` and `https://x.com/` are one page).
- **robots.txt**, fetched once per origin, with the reference's precedence rule: the
  longest matching rule wins and `Allow` wins a tie.
- **`ferret crawl`** and an MCP tool.

## What is explicitly NOT covered

- **`strategy: sitemap`, `map` and `auto`.** Sitemap discovery, sitemap index recursion and
  the URL-only map output are their own surface; naming one answers with a notice.
- **Conditional requests.** `crawl_etags` exists in the schema and nothing uses it yet.
- **Per-page `evidence[]`.** The capture has it; this port returns pages without evidence
  and the comparison test says so explicitly rather than pretending the field was empty.
- **Token budgets and `dropped_over_budget`.** Truncation by tokens needs the token counter.
- **The SSRF guard.** The reference rejects private addresses; this port crawls
  same-origin only and has no `fetch`-level guard yet, which is a gap recorded here rather
  than a behaviour quietly missing. It arrives with `serve` (m7), where a public endpoint
  makes it load-bearing.

## Parity layer this change is accountable for

**Shape parity**, over captures this change takes itself. The traversal is compared against
the five captures on the fields it implements; `evidence` and `content_completeness` are
reported as excluded with the reason, because a comparison that silently ignores a field is
worse than one that names it.
