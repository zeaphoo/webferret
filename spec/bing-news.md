# Bing News: the news vertical reached through the ordinary search endpoint

Same origin and same session shape as the web adapter; different query parameters, different markup,
and a different pool entry with its own weight. It is an adapter of its own rather than a flag on the
web engine, because the two parse differently and an engine whose identity depends on a parameter
cannot be compared with another implementation **by name**.

Its telemetry name is `bing_news`, with the underscore.

## The request

`https://www.bing.com/search` with:

| parameter | value |
|---|---|
| `q` | the query |
| `filters` | `tnews` — the news vertical |
| `form` | `YFNR` — the news form id |
| `cc` | the caller's country, lowercased, **when one was named** |
| `mkt` + `setlang` | `en-US` + `en` when no country was named |

A named country replaces the default market rather than joining it: a country is a more specific
answer than a market, and sending both has the market win on some rollouts.

Space is encoded as `+` (form encoding), not `%20`. Everything outside `[A-Za-z0-9\-_.~]` is
percent-encoded.

## Failure mapping

Before parsing, the answer is judged:

| condition | failure |
|---|---|
| transport or timeout | `Timeout` / `Error`, and the message names the adapter |
| HTTP 429 | `RateLimit`, with no retry hint (the header is not read) |
| a challenge page | `Challenge` — a captcha that parses as zero results makes a blocked pool look healthy |
| any other non-2xx | `Error`, with the status |

## Parsing four markups

The layout differs by rollout and by whether the news rail rendered inline, so four selectors are
tried as one group:

| role | selectors |
|---|---|
| item | `.news-card`, `.news-card-body`, `.nws_itm`, `li.b_algo` |
| title link | `a.title`, `a[data-id]`, `h2 a`, `h3 a`, `a.news-card-title` |
| snippet | `.snippet`, `.news-card-body-text`, `.b_caption p`, `.news-snippet` |
| date | `.news_dt`, `.source time`, `time`, `span[aria-label]` |

Parsing one and calling the rest "no results" is how a vertical silently stops working when a frontend
ships. `li.b_algo` is included as a fallback, because a plain web item is a better answer than a miss
when the news rail did not render.

An item with no link, no href, or no title is skipped, and `rank` is assigned from position in the
output, so it is contiguous.

The tracker URL is decoded before it is reported, using the same decoder as the web adapter: the
`href` is a redirect through Bing's own domain and the result's URL must be the destination.

## Dates

A card's date is read from the date element, or from the snippet when the element is empty — the
visible element is often left blank for Bing's own script, with the value in `aria-label`.

Two families are recognised, and each candidate text is tried against both:

- **absolute ISO**: `YYYY-MM-DD` as a token, reported as `YYYY-MM-DDT00:00:00.000Z`
- **absolute written**: `Mon D, YYYY` (three-letter month, case-insensitive), same output shape, with
  the day and year range-checked (1900..=2200, 1..=31)
- **relative**: `N days`, `N weeks`, `N months` before now; `N hours` and `N minutes` are today. The
  result is a date with no time, because a news card's timestamp is not precise enough to carry one.

Rules that keep this honest:

- A window of three words that is not a month means **this window** is not a date, not that the text
  has none. A card reading "Published Jan 15, 2025" must not lose its date to the first word.
- An undated card reports no date. Inventing one would make an undated result look recent.
- A month is 30 days, the same approximation the date-hint parser uses.

## Acceptance

| pin | means |
|---|---|
| the URL carries `filters=tnews`, `form=YFNR`, `mkt=en-US`, and `q` space-encoded as `+` | the request |
| a named country emits `cc=de` and no `mkt` | the market rule |
| `.news-card` and `.nws_itm` both parse, with both a relative and a written date | the markup group |
| `li.b_algo` parses as a fallback | not a miss |
| `2025-03-04 — …` in the snippet is read | the ISO form |
| a card with no date has no date | no invention |
| an empty page is no results | the abstention |
