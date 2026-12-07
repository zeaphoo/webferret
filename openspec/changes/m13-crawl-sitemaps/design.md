# Design — sitemap crawls and polite revalidation

## Seeds are not traversal

A sitemap's job is to tell a crawler which URLs exist; it does not say how to walk them. So
discovery happens once, before the loop, and its output is appended to the ordinary frontier at
depth 0. `bfs`, `dfs`, `sitemap` and `auto` then differ only in what is queued before the loop and
which end is popped — the wave logic, polishing, bounds and link extraction are shared.

`map` reuses the same loop with the page-body push removed. That keeps link discovery identical,
which is the property a caller comparing `map` with a crawl depends on: the two see the same links.

## Discovery is bounded before it starts

Sitemap discovery can be arbitrarily large: an index can name thousands of children and a urlset
can name a million URLs. A crawl whose first action is unbounded is not a bounded crawl. So the
discovery path has its own deadline (20 s), document count (10), one index level and URL cap
(5 000). `max_pages` still governs how many are actually read.

## The gate is per origin, not per host

A crawl is same-origin by construction (scheme, host and port), so one gate is the whole politeness
policy. The gate is a `tokio::sync::Mutex<Instant>` — holding it *is* the claim on the next start
slot; the sleep happens inside the lock, and the network call happens outside it. That gives spaced
starts with overlapping responses, which is what `crawl_concurrency` is for. A per-host gate would
be the same object, and would invite the idea that a crawl can leave the origin.

## Wave budget arithmetic

`max_pages` is counted in **requests started**, not pages succeeded, because a failed page has
already spent a request (the clone makes the same choice). The wave loop therefore sizes itself
against `started_pages + wave.len()`, not against `pages.len()`. Without that, concurrency 4 could
overshoot a budget of 10 by three requests — the exact class of bug a polite crawler must not have.

## Validators, and the 304 trap

The store already had the reference's `crawl_etags` table. What it did not have was a writer, or a
conditional request. The fetch path gains `fetch_with_conditional`; `fetch` stays the same call.

Two rules are easy to get wrong:

1. **A 304 must not be stored.** It has no body. Writing it through the normal `store_outcome` path
   replaces the cached page with an empty one — which happened during development, and is why the
   integration test asserts the second run's markdown rather than only the 304 count.
2. **A 304 with no stored copy must not loop.** A validator can outlive the row (cleared cache,
   different data directory). The crawler reads the page once without a validator instead of
   re-sending the same condition.

`force_refresh` disables validators: a caller asking for the page is not asking "has it changed".

## Selector text

`watch` already had the selector in the row and dropped it. The fix hashes the selected text, not
the page, and treats a selector with no matches as an error. The alternative — hashing the empty
view — reports "unchanged" forever after a site renames a container, which is the failure a scoped
watch exists to prevent.

## Divergences

| # | divergence | reason |
|---|---|---|
| D-13.1 | real conditional requests, unlike the reference's content-hash-only table | the reference's own migration records the limit; the table already existed here |
| D-13.2 | `map` reuses the crawl loop and reads pages for links | a separate light fetcher would be a second HTTP path with its own failures |
| D-13.3 | a selector with no match is a failed check | an empty view would hide a renamed container |
