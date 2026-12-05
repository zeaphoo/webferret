# The cache, as a surface rather than a detail

## Why

`fetch` has been served from the cache since `m2-storage-cache`, and `search` has stored
answers since the same change. Both treat the store as an implementation detail: a caller can
benefit from it and cannot look at it. The reference has a seventh tool for that — one tool,
four verbs, sharing a flag namespace — and a caller who never sees it has no way to ask what is
in the store, how big it is, what changed since a fetch, or how to get rid of one host.

`m5b-watch` also needs this change's change detector: a watch is a change check on a schedule.

## What changes

- **The `cache` tool**, with the reference's precedence: change check, then stats, then clear,
  then the default read. Six new type shapes through the contract and **10 new captures**,
  taking shape parity from 96 to **106 files**.
- **A filtered read**: full-text query, URL GLOB, and a `since` bound, intersecting, with the
  reference's default limits (5 for a read, 100 for a sweep).
- **The FTS sanitizer, ported.** Terms are implicitly AND-ed here, which is the opposite of
  `find-similar` — and both funnel through one function, as in the reference. A query that is
  only reserved words (`AND OR`) stays a syntax error, because an empty result would answer a
  question that never ran.
- **`max_tokens_out`**, the project's first token budget: a cl100k tokenizer with the
  vocabulary compiled in, and the reference's cut preference — sentence, then paragraph, then
  heading, each only past 70% of the head, else a hard cut with a marker. Bodies past the
  budget are emptied, never dropped.
- **Change detection**: re-fetch, compare body *and* status, and summarise in lines. The
  summary's line counting is the reference's *global* min of removals and insertions, which is
  not the per-run pairing the rendered diff uses; both are now tested.
- **`ferret cache`**: `stats` (the contract's shape), `info` (the inspector's extra columns),
  `search`, `clear`, `check-changes`, and the existing `ls`/`get`/`rm`/`purge`.

## Explicitly not covered

- **`mode: hybrid`.** Recognised, parsed, and named as unavailable: it needs an embedding index
  and an ONNX model this build does not ship. The request falls through to `fts` with a line on
  stderr. The reference's fallback is the same *when its provider is missing* — but its provider
  is never missing, it downloads a model **inside the request**, which is divergence D-2. The
  capture for this case was abandoned after 180 s with no output: that is the download, observed.
- **The vector index itself, the embedding backfill and `cache stats`' vector fields.**
- **`clear` without a filter.** Refused by name, as the reference refuses it: deleting
  everything is `ferret cache purge`, a request that says what it means.

## Parity claimed

**Shape parity only** for the whole tool, plus **exact output on seven of the eight
non-destructive captures**. The one that differs is `max_tokens_out`, by a single token, and
the reason is measured and recorded rather than tuned away.
