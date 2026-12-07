# Implementation plan — sitemap crawls and polite revalidation

Three slices, each independently reviewable.

## A. Sitemaps (pure)

Parser, ordering, candidate composition. No I/O, so the tests are exhaustive and fast.

## B. The crawl loop (I/O, loopback tests)

- seeds for `sitemap`/`map`/`auto`;
- wave loop with a shared start gate;
- map answer without bodies;
- ETag write/read and the 304 path.

The integration tests use one small loopback server per file. That is the smallest setup that
proves discovery + fetch + extraction + answer shape together; a mocked `Fetcher` would bypass the
HTTP rung, which is where a non-HTML sitemap can go wrong.

## C. Watch selector

`selector_text` is pure; the check path uses it. No new network behaviour, so the existing watch
tests keep their meaning.

## Risks

- **Budget overshoot under concurrency.** Pinned by counting requests started.
- **304 stored as a page.** Pinned by the second run's markdown assertion.
- **Sitemap recursion.** One level, capped, with a deadline.
- **Selector silently empty.** A no-match selector is an error.
