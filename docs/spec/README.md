# Behaviour specifications

This directory documents **how each subsystem is expected to behave**: inputs, outputs, refusal
sentences, invariants, ordering, and the cases that are deliberately not handled. It is the
long-form companion to the code, not a second implementation.

## How it relates to the rest of the repository

- [`../protocol.md`](../protocol.md) defines the transports, envelopes, field-presence rules, and
  closed value sets.
- `testdata/snapshots/` pins the observed wire output; `cargo test --workspace` checks every
  captured payload deserializes, round-trips, and keeps its key set.
- Source modules name the specification they implement in their module docs.
- The files here are documentation: they are not loaded at runtime and are not checked by CI.

When behaviour changes, update the specification, the snapshots, and the code together. A
specification that no longer matches the code is a documentation bug, not an optional extra.

## What is here

| file | covers | module |
|---|---|---|
| `agents.md` | the eight MCP clients, their files and key paths | `ferret-ops/src/agents.rs` |
| `bing-news.md` | the news vertical: request, failure mapping, four markups, dates | `ferret-search/src/engines/bing_news.rs` |
| `browser-actions.md` | actions, screenshots, and the borrowed session `use_auth` | `ferret-fetch/src/action.rs`, `auth.rs` |
| `browser-session.md` | launch flags, the settle loop, and what is not read | `ferret-fetch/src/browser/session.rs` |
| `cache-filter.md` | the three cache narrows, FTS sanitising, change detection | `ferret-store/src/filter.rs` |
| `clone.md` | scope, render, rewrite, assets, path map, resume, limits | `ferret-clone/src/*` |
| `crawl.md` | strategies, waves, pacing, bounds, revalidation | `ferret-fetch/src/crawl.rs` |
| `cache-tool.md` | the four cache verbs, their precedence and refusals | `ferret-fetch/src/cache_tool.rs` |
| `diff.md` | two texts in, a unified diff / hunks / summary out | `ferret-store/src/diff.rs` |
| `domain-routing.md` | what the routing table learns, and when it expires | `ferret-store/src/routing.rs` |
| `doctor.md` | the probes, and the difference between `fixable` and a fix | `ferret-ops/src/doctor.rs` |
| `embeddings.md` | the opt-in service, the local vector table, backfill and the three consumers | `ferret-embed/*`, `ferret-store/src/vectors.rs` |
| `extract.md` | body → markdown, metadata, links, images, thin flag | `ferret-fetch/src/extract.rs` |
| `extract-modes.md` | metadata, selector, tables, structured, brand, site and named shapes | `ferret-fetch/src/extract_tool.rs` |
| `fetch-view.md` | one section, a character bound, cache-only mode and PDFs | `ferret-fetch/src/fetch_view.rs` |
| `fanout.md` | query lists and the two bounded variants | `ferret-search/src/fanout.rs` |
| `find-similar.md` | up to three retriever legs, reciprocal-rank fusion, and the advisory | `ferret-search/src/similar.rs` |
| `health.md` | the five states, and what each one means | `ferret-ops/src/health.rs` |
| `intent.md` | vertical routing, error tokens, date hints | `ferret-search/src/intent.rs` |
| `key-terms.md` | document or concept → terms → an FTS expression | `ferret-search/src/key_terms.rs` |
| `ledger.md` | the on-disk engine health record and its backoff | `ferret-search/src/ledger.rs` |
| `off-query.md` | when a whole engine answer is about something else | `ferret-search/src/off_query.rs` |
| `search-filters.md` | domain, phrase, date and time-window narrows — and the cache rule | `ferret-search/src/filters.rs` |
| `search-read.md` | reading result pages: passages, evidence, citations, budgets | `ferret-fetch/src/page_read.rs` |
| `open.md` | archive vs directory serving, the main-page redirect, state privacy | `ferret-pack/src/serve.rs`, `open.rs` |
| `pack.md` | mirror walk, main page, metadata, deterministic ZIM output | `ferret-pack/src/pack.rs` |
| `proxy.md` | the outbound proxy, its scope, and the loopback bypass | `ferret-config/src/lib.rs`, `ferret-http`, `ferret-tls` |
| `rerank.md` | the opt-in second opinion: request, rules, threshold, fallback | `ferret-search/src/rerank.rs` |
| `robots.md` | what a crawler honours, and what it does not | `ferret-fetch/src/robots.rs` |
| `serve-auth.md` | the bind gate, the request gate, the token rules | `ferret-serve/src/auth.rs` |
| `serve-errors.md` | the envelope and the status classification | `ferret-serve/src/errors.rs` |
| `serve-limits.md` | body caps, deadlines, concurrency, clamps | `ferret-serve/src/limits.rs` |
| `serve-mcp.md` | MCP over StreamableHTTP: auth, methods, hosts, sessions | `ferret-serve/src/lib.rs` |
| `serve-openapi.md` | the two discovery documents a REST client needs | `ferret-serve/src/openapi.rs` |
| `serve-routing.md` | path → route, and the order of method / auth / body | `ferret-serve/src/router.rs` |
| `serve-runtime.md` | the socket layer: bind, accept, cap, translate | `ferret-serve/src/lib.rs` |
| `site-extractors.md` | the ten site shapes, host matching, block detection, boundaries | `ferret-fetch/src/site/*` |
| `sitemaps.md` | sitemap discovery, parsing, ordering and validators | `ferret-fetch/src/sitemap.rs` |
| `ssrf.md` | the address classes, the three guards and the resolved gate | `ferret-fetch/src/ssrf.rs` |
| `stealth.md` | the three modes, the fingerprint layers, and what is not spoofed | `ferret-fetch/src/stealth.rs` |
| `status.md` | the status bag and its absent-subsystem vocabulary | `ferret-ops/src/status.rs` |
| `tls-tier.md` | the impersonating client in the fetch ladder, and its three modes | `ferret-fetch/src/lib.rs`, `ferret-tls` |
| `tokens.md` | measuring, cutting, and spending one budget across rows | `ferret-core/src/tokens.rs` |
| `url-normalisation.md` | what counts as "the same page", quirks included | `ferret-store/src/url.rs` |
| `config-edit.md` | `config --set/--unset`: validation before write, refusal by name, `0600` | `ferret-config/src/edit.rs` |
| `warmup.md` | the one-time local costs, and what is deliberately not contacted | `ferret-ops/src/warmup.rs` |
| `verify.md` | what `verify` probes, and why `skipped` passes | `ferret-ops/src/verify.rs` |
| `watch.md` | a URL, an interval, and a check that runs on request | `ferret-store/src/watch.rs`, `ferret-fetch/src/watch.rs` |

Each document is written to be sufficient and no more: an implementer should be able to build the
module from it and verify against the snapshots.

## Licence

Apache-2.0, the same as the rest of the repository. See [`../../LICENSE`](../../LICENSE).
