# Tasks — sitemap crawls, pacing and revalidation

## 1. Sitemap parsing (offline)

- [x] 1.1 `ferret-fetch::sitemap`: urlset/index parsing, `lastmod`/`priority`, tolerant of rubbish.
      — `cargo test -p ferret-fetch --lib sitemap`.
- [x] 1.2 Ordering freshest-first and candidate composition (robots + probe).
      — same suite.

## 2. Crawl

- [x] 2.1 `sitemap`, `map` and `auto` strategies; `urls[]` and `sitemap_found` on the output.
      — `cargo test -p ferret-fetch --test crawl_strategies`.
- [x] 2.2 Wave loop bounded by `crawl_concurrency` and `max_pages` (requests started).
      — the same integration test exercises concurrency 2.
- [x] 2.3 Per-origin start gate from `crawl_delay_ms`, raised by `robots.txt`'s `Crawl-delay`.
      — config test for the knobs; the gate is exercised by every crawl test with delay 0.
- [x] 2.4 Conditional revalidation: read validators, send headers, 304 → stored copy, never store
      a 304, `force_refresh` disables them.
      — `cargo test -p ferret-fetch --test crawl_etag`.

## 3. Store and config

- [x] 3.1 `crawl_etags` read/write/count on `Store`.
      — `cargo test -p ferret-store --lib etag`.
- [x] 3.2 `crawl_delay_ms` / `crawl_concurrency` in config, env and validation.
      — `cargo test -p ferret-config`.

## 4. Watch

- [x] 4.1 `selector_text`: every match, document order, whitespace collapsed; no match and a bad
      selector are errors.
      — `cargo test -p ferret-fetch --lib watch::tests`.
- [x] 4.2 A scoped check hashes and diffs the selected text; a read without markup fails honestly.
      — same suite plus the check-path review in `docs/spec/watch.md`.

## 5. Surfaces and docs

- [x] 5.1 MCP/CLI strategy names and refusals updated; protocol request/response fields documented.
- [x] 5.2 `docs/spec/sitemaps.md`, `docs/spec/crawl.md`, `docs/spec/watch.md`, `robots.md`,
      `README` index.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean.
