# The specification set

This directory is **behaviour, written down** — the part of webferret that is unambiguously
original work, and the part that can be licensed permissively.

## Why it exists

`crates/` began as a Rust port of [wigolo](https://github.com/KnockOutEZ/wigolo) (TypeScript,
AGPL-3.0-only). A port is a derivative work: the language changed, the expression did not. So the
implementation stays AGPL-3.0, and stays that way until either its author grants other terms or the
remaining derived code is replaced by an implementation written from these documents.

Thirty-one modules have gone through that. The rest are listed as *unverified* in `PROVENANCE.md`:
their headers neither claim nor deny an upstream source, and until each is re-derived or confirmed
original, the licence question is open.

These documents are a different asset. They describe **what the tools do** — inputs, outputs,
refusal sentences, invariants, ordering — in terms any implementation can satisfy. They are derived
from two sources that are not code:

* the 147 captured responses in `parity/golden/`, which are facts about behaviour, and
* the published tool descriptions and error vocabulary.

An implementation written from these, by someone who has not read the TypeScript, is an independent
work and may carry any licence its author chooses.

## What is here

Every document below was written from captures and observable behaviour, and each names the
module that was re-derived from it. Two have no such module yet because what they cover lives in
modules listed as *unverified* in `PROVENANCE.md`.

| file | covers | rewritten from it |
|---|---|---|
| `bing-news.md` | the news vertical: request, failure mapping, four markups, dates | **`ferret-search/src/engines/bing_news.rs`** |
| `browser-session.md` | launch flags, the settle loop, and what is not read | **`ferret-fetch/src/browser/session.rs`** |
| `cache-filter.md` | the three cache narrows, FTS sanitising, change detection | **`ferret-store/src/filter.rs`** |
| `cache-tool.md` | the four cache verbs, their precedence and refusals | **`ferret-fetch/src/cache_tool.rs`** |
| `diff.md` | two texts in, a unified diff / hunks / summary out | **`ferret-store/src/diff.rs`** |
| `doctor.md` | the probes, and the difference between `fixable` and a fix | **`ferret-ops/src/doctor.rs`** |
| `extract-modes.md` | metadata, selector and tables — and the three modes that refuse | **`ferret-fetch/src/extract_tool.rs`** |
| `extract.md` | body → markdown, metadata, links, images, thin flag | **`ferret-fetch/src/extract.rs`** |
| `fanout.md` | query lists and the two bounded variants | **`ferret-search/src/fanout.rs`** |
| `find-similar.md` | two retriever legs, reciprocal-rank fusion, and the advisory | **`ferret-search/src/similar.rs`** |
| `health.md` | the five states, and what each one means | **`ferret-ops/src/health.rs`** |
| `intent.md` | vertical routing, error tokens, date hints | **`ferret-search/src/intent.rs`** |
| `key-terms.md` | document or concept → terms → an FTS expression | **`ferret-search/src/key_terms.rs`** |
| `ledger.md` | the on-disk engine health record and its backoff | **`ferret-search/src/ledger.rs`** |
| `off-query.md` | when a whole engine answer is about something else | **`ferret-search/src/off_query.rs`** |
| `robots.md` | what a crawler honours, and what it does not | **`ferret-fetch/src/robots.rs`** |
| `serve-auth.md` | the bind gate, the request gate, the token rules | **`ferret-serve/src/auth.rs`** |
| `serve-errors.md` | the envelope and the status classification | **`ferret-serve/src/errors.rs`** |
| `serve-limits.md` | body caps, deadlines, concurrency, clamps | **`ferret-serve/src/limits.rs`** |
| `serve-openapi.md` | the two discovery documents a REST client needs | **`ferret-serve/src/openapi.rs`** |
| `serve-routing.md` | path → route, and the order of method / auth / body | **`ferret-serve/src/router.rs`** |
| `serve-runtime.md` | the socket layer: bind, accept, cap, translate | **`ferret-serve/src/lib.rs`** |
| `status.md` | the status bag and its absent-subsystem vocabulary | **`ferret-ops/src/status.rs`** |
| `tokens.md` | measuring, cutting, and spending one budget across rows | **`ferret-core/src/tokens.rs`** |
| `url-normalisation.md` | what counts as "the same page", quirks included | **`ferret-store/src/url.rs`** |
| `verify.md` | what `verify` probes, and why `skipped` passes | **`ferret-ops/src/verify.rs`** |
| `watch.md` | a URL, an interval, and a check that runs on request | **`ferret-store/src/watch.rs`, `ferret-fetch/src/watch.rs`** |
| `agents.md` | the eight MCP clients, their files and key paths | **`ferret-ops/src/agents.rs`** |
| `ssrf.md` | the address classes, the three guards and the resolved gate | **`ferret-fetch/src/ssrf.rs`** |

Each is written to be sufficient and no more: an implementer should be able to build from it and
verify against the captures, without needing the original.

## Licence

The documents in this directory are licensed **Apache-2.0** (see `LICENSE`). They are original
prose describing observable behaviour. The captures under `parity/golden/` are records of program
output and are redistributed as test fixtures.
