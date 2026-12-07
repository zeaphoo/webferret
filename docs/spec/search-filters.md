# Search filters: what narrows a fused result set

`search` accepts four narrows — domain allow/deny, an exact phrase, absolute date bounds, and a
relative time window. They run **after fusion and before telemetry and truncation**, so the counts a
caller reads describe the answer they received.

## Order of operations

1. Dispatch and fuse.
2. Apply every narrow; a result must satisfy all of them.
3. Compute `kept`, `dedup_kept`, `engines_used` and `status` from what survived.
4. Truncate to `max_results`.

A filter that removes everything is `status: empty`, `reason: no_results` — even when an engine
failed, because the web answered and the narrows rejected the answer. `failed` remains reserved for
"no answer could be obtained".

## Domain filters

`include_domains` and `exclude_domains` are host lists. A host matches an entry when it **is** the
entry or a **subdomain** of it:

- `example.com` matches `example.com` and `docs.example.com`;
- it does **not** match `notexample.com` (a string suffix is not a boundary);
- `www.example.com` is a distinct host, because it is.

An entry may be a bare host or a full URL; the scheme and path are dropped. An exclude always wins
over an include. A URL with no host matches nothing, and survives only when no include list was
given. Case is ignored.

## Exact phrase

`exact_match: true` requires the query's phrase in each result's **title or snippet**.

The phrase is the first double-quoted run in the query, or the whole query when it has none. Both
sides are lowercased with whitespace collapsed; a hyphen is also tried as a space, so
`sqlite-vec` and `sqlite vec` match each other. The URL is not searched: a slug is not a phrase.

This is a post-filter, not an engine operator: an engine that ignores quoting cannot smuggle a
non-matching page into the answer.

## Date bounds

`from_date` and `to_date` are inclusive `YYYY-MM-DD` bounds, validated before dispatch. A malformed
date is refused with the field name.

A result with a known `published_date` (or `freshness_signal.published_date`) outside the bounds is
dropped. An **undated** result passes: the bound is a precision filter, not a claim that every page
states a date. Dates are compared as ISO text, so the comparison is chronological.

`time_range` (`day`, `week`, `month`, `year`) is a coarse spelling of `from_date`: it resolves to
`today - N days` against the current UTC day, where a month is 30 days and a year is 365. It cannot
be combined with `from_date`/`to_date`; a call with both is refused rather than guessed at.

Engines that support a date filter (the paper vertical) still receive the resolved bounds.

## The answer cache

The answer cache is keyed by the query alone, so:

- a **narrowed** search neither reads nor writes it — a filtered answer stored under the bare query
  would later replay as the whole answer;
- the cache therefore only ever holds unfiltered answers;
- a cache **replay** applies the current call's narrows to the stored results, which is what makes
  `ultra-fast` (cache-only) safe for a narrowed call.

`ultra-fast` with a miss returns an empty answer and a notice; it never dispatches.

## Acceptance

| pin | means |
|---|---|
| an excluded host removes its results and `dedup_kept` drops | counts describe the received answer |
| `example.com` matches `docs.example.com` but not `notexample.com` | the subdomain boundary |
| a filter that removes every result is `empty`, not `failed` | the status rule |
| `exact_match` keeps a result whose title contains the phrase and drops one whose title does not | phrase in title or snippet |
| an undated result passes `from_date`; a dated one before it does not | precision, not exclusion |
| `time_range: week` resolves to seven days back | one calendar helper |
| `time_range` + `from_date` is refused | no silent precedence |
| a narrowed search does not store an answer; an unfiltered call dispatches again | cache key honesty |
| `ultra-fast` replays and filters, or returns a miss notice | the cache-only tier |
