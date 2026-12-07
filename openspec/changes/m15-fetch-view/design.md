# Design — the fetch view

## After the ladder, before the budget

A section and a character bound are views of bytes that were already read. They therefore run after
`Fetcher::fetch` and before `max_chars`/`max_tokens_out`, so each later bound applies to what the
earlier one produced. Putting them inside the ladder would make them tier-specific, and a cached
read would behave differently from a fresh one.

`ferret_core::text` holds the two pure operations, because `search`'s page reading needs heading
parsing too (`page_read` already splits blocks by blank lines, not headings). `fetch_view` applies
them to a `FetchOutput`.

## A missing section empties the body

The temptation is to return the full page with `section_matched: false` so the caller has
*something*. That is the silent-failure shape this project refuses: a caller that asked for
"Install" and got the whole page cannot tell the section was missing except by reading a boolean it
may not check. Empty body + false is unambiguous.

## Cache-only is a separate entry point

`FetchRequest` is used by the ladder, the crawler, watch and the clone; adding a mode field would
touch every call site to say "default". Instead `Fetcher::cache_only` reads `get_content` (stale
rows allowed) and returns the ordinary cached payload, or `cache_miss`. The MCP/CLI `mode` is a
surface concern that chooses between that method and `fetch`.

`cache_miss` is a machine failure, not a page failure: the page may be perfectly reachable, and a
miss cached as a page failure would outlive the empty cache that caused it.

## PDFs

`pdf-extract` takes the bytes already in memory, so there is no temp file and no second download.
Detection is content type **or** `%PDF` magic, because `application/pdf` is often missing and
magic bytes do not lie. Extraction failure (encrypted, malformed, no text layer) falls through to
the existing byte-serving branch: the page was read, and the text is what could not be recovered.
This is why the integration test has an "unreadable PDF" case that asserts success, not an error.

## Stealth

The project's browser policy is a managed Chrome for Testing build with no fingerprint hardening.
`mode: stealth` is accepted by the type for compatibility and refused by the surface with a
sentence naming `render_js`. Shipping the label over an ordinary browser would be a claim the
binary cannot keep.

## Divergences

| # | divergence | reason |
|---|---|---|
| D-15.1 | `mode: stealth` refused instead of running a full browser | no stealth policy ships, by decision |
| D-15.2 | PDF parse failure falls back to bytes | a read that succeeded should not become an error |
| D-15.3 | section miss empties the body (reference behaviour confirmed by its comment) | visibility over convenience |
