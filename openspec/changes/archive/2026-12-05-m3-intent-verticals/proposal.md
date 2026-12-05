# Six pools, and the classifier that picks one

## Why

Two of the twelve remaining parity disagreements are not about the network at all:

```
t01  latest rust release notes   reference: 4 engines   port: bing, duckduckgo, wikipedia
m01  rust error handling         reference: 5 engines   port: bing, duckduckgo, wikipedia
```

The reference routed those queries to its `news` and `code` pools and dispatched
engines this port has never had. The port asked its three general engines — including
two the reference never used for those queries. `parity live` reports it as "port
dispatched engines the reference does not have: [bing, wikipedia]", which is exactly
what it is.

So this is the missing half of the search core: a classifier that picks a vertical, and
five engine pools for it to pick from.

## What changes

- **`intent` becomes the reference's router**, ported rather than approximated: its
  regex families in its order, the strict-versus-broad split in the error-token rules,
  and `parse_date_hint`'s fifteen forms. Today's version differs in a way that costs
  engine pools — it routes an error token to `code`, while the reference merely uses an
  error token to *suppress* `docs`.
- **Six vertical pools**, with the reference's weights, quality tiers and `optIn` flags.
- **Thirteen engines**, being the keyless ones the four measurable verticals need:
  `news` (hn-algolia, lobsters, bing-news), `code` (github-code, stackoverflow, devdocs,
  mdn, crates-io), `docs` (mdn, devdocs), `papers` (arxiv, semantic-scholar, openalex,
  dblp, openreview). They are dispatched per vertical instead of as one flat roster.
- **`category` now selects a pool** instead of being recorded in
  `query_understanding.intent` while every engine still runs.

## What is explicitly NOT covered

- **The `images` vertical and its two engines.** `ddg-image` and `brave-image` return a
  different result shape (asset URL, thumbnail, dimensions) that the search payload's
  `images[]` exists for; porting the engines without the shape work would produce
  results no caller can use. Deferred to `m3a`.
- **The opt-in long-tail engines** — `mojeek`, `marginalia`, `mwmbl`. The reference marks
  all three `optIn: true`, so they never run unless named; they add no parity signal to
  a default query and are the three that need HTML scraping rather than a JSON API.
  Deferred to `m3a`.
- **`brave` and `brave-image`**, which are key-gated in the reference: with no
  `BRAVE_API_KEY` configured they do not exist in its pool either, so omitting them is
  the same behaviour.
- **Array queries and the auto-rewrite fan-out.** The reference accepts `query: string[]`
  and fires concurrent variants (rare-term quoting, entity-qualified, error-token bare
  form). That is real surface this port lacks, but it is not what `t01`/`m01` measure —
  those two are vertical routing. `m3b` owns it.
- **`RssFeedEngine`** in `news`, which only exists when the caller configured feeds.

## Parity layer this change is accountable for

**Degradation parity**, for the first time by closing a gap rather than documenting
one: `t01` and `m01` should agree, and the engine-name sets should match per vertical.

Shape parity must not regress, and there is a specific risk to watch: a vertical's
engines produce `results[]` with the same field set, so a paper result and a web result
must serialise identically. `contracts/fields.md` is the authority and the shape check
runs over all 71 captures.

Ranking parity becomes measurable for the first time in principle — `papers` results
have `published_date` on most rows — but this egress still cannot judge a healthy SERP,
so nothing is claimed there.
