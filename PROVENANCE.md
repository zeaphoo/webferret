# Provenance

What in this repository is original, what is a port, and what has been rewritten.

## The situation, stated plainly

`crates/` began as a Rust port of [wigolo](https://github.com/KnockOutEZ/wigolo) (TypeScript,
`AGPL-3.0-only`). A port of that kind is a derivative work: the language changed, the expression
largely did not. For most of this repository's life it therefore carried `AGPL-3.0-only`, and it
carried it honestly rather than as a formality.

Three things were done about it, and this file records all three:

1. **Code that was not needed was deleted.** Deleting code needs no permission and no rewrite. The
   `m10-drop-research-agent` change removed two crates — 5,752 source lines and the most explicitly
   transcribed modules in the tree. A later sweep removed every remaining unreferenced item: eleven
   dead functions (`SearchService::raw_pool`, `Transport::is_degraded`, `EngineQuery::with_dates`,
   `SearchRequest::cache_key`, `score::is_off_query`, `engines::looks_like_empty_serp`,
   `error::cli_search_failed`, `TriState::is_present`, `cft::{stable_version, executable_for}`,
   `HttpError::is_transport`), three dead APIs on the store and MCP surfaces, `verify::default_home`,
   and fourteen dependency edges no code used — plus two now-unused entries in the workspace's
   dependency table. Several of them carried doc comments claiming a caller that did not exist, which
   is the fingerprint this file is about.
2. **Every module whose header declared an upstream source was re-derived from specification** — 31
   modules, written against `spec/<topic>.md` and the captured responses, with the TypeScript not
   open. No such header remains in the tree.
3. **The repository was relicensed Apache-2.0** once (1) and (2) were done, as the file's own earlier
   criterion said it should be. `LICENSE` holds the full text.

The repository owner took decision (3). It is recorded here rather than only in the commit log,
because it is the one claim in this file that a reader is entitled to check and disagree with.

## Status per module

`rewritten` means: written against `spec/<topic>.md` and the captured responses, with the
TypeScript **not** open, and the structure and naming chosen for this codebase.

| module | status | note |
|---|---|---|
| `ferret-store/src/diff.rs` | **rewritten** | `spec/diff.md`; 6/6 captures still byte-exact |
| `ferret-store/src/watch.rs` | **rewritten** | `spec/watch.md`; the captured ids still match |
| `ferret-fetch/src/watch.rs` | **rewritten** | `spec/watch.md`; 11/13 offline by value |
| `ferret-serve/src/openapi.rs` | **rewritten** | `spec/serve-openapi.md`; the document is now built from the wire types |
| `ferret-serve/src/router.rs` | **rewritten** | `spec/serve-routing.md`; 8/8 offline serve captures |
| `ferret-fetch/src/extract_tool.rs` | **rewritten** | `spec/extract-modes.md`; 8/8 captures still byte-exact |
| `ferret-search/src/off_query.rs` | **rewritten** | `spec/off-query.md`; stopword table stays (recorded below), logic re-specified |
| `ferret-search/src/similar.rs` | **rewritten** | `spec/find-similar.md`; 6 captures by shape, scoring rules by test |
| `ferret-search/src/intent.rs` | **rewritten** | `spec/intent.md`; the error-token regexes stay (they are the rule), the router is re-derived |
| `ferret-search/src/patterns.rs` | **rewritten** | no global pattern cache; callers hold their compiled patterns |
| `ferret-search/src/key_terms.rs` | **rewritten** | `spec/key-terms.md`; the 118-word stopword list stays (recorded below) |
| `ferret-search/src/fanout.rs` | **rewritten** | `spec/fanout.md` |
| `ferret-store/src/filter.rs` | **rewritten** | `spec/cache-filter.md`; the cache captures still pass |
| `ferret-fetch/src/ssrf.rs` | **rewritten** | `spec/ssrf.md`; the pinned refusal strings in the watch captures are byte-exact |
| `ferret-fetch/src/extract.rs` | **rewritten** | `spec/extract.md`; divergence `D-7` documents what is not comparable |
| `ferret-ops/src/verify.rs` | **rewritten** | `spec/verify.md`; `o04` still compared by shape and status arithmetic |
| `ferret-fetch/src/browser/session.rs` | **rewritten** | `spec/browser-session.md`; properties argued from code, live path still unmeasured |
| `ferret-fetch/src/cache_tool.rs` | **rewritten** | `spec/cache-tool.md`; 10 cache captures still compared |
| `ferret-search/src/engines/bing_news.rs` | **rewritten** | `spec/bing-news.md`; the vertical's query shape is unchanged |
| `ferret-ops/src/doctor.rs` | **rewritten** | `spec/doctor.md`; `o03` still compared |
| `ferret-serve/src/lib.rs` | **rewritten** | `spec/serve-runtime.md`; 8/8 offline serve captures |
| `ferret-serve/src/limits.rs` | **rewritten** | `spec/serve-limits.md`; the body cap now actually bounds the read |
| `ferret-serve/src/auth.rs` | **rewritten** | `spec/serve-auth.md` |
| `ferret-ops/src/agents.rs` | **rewritten** | `spec/agents.md`; the eight clients and their key paths are data |
| `ferret-search/src/ledger.rs` | **rewritten** | `spec/ledger.md` |
| `ferret-ops/src/health.rs` | **rewritten** | `spec/health.md`; `o02` still compared |
| `ferret-ops/src/status.rs` | **rewritten** | `spec/status.md`; `o01` still compared |
| `ferret-core/src/tokens.rs` | **rewritten** | `spec/tokens.md` |
| `ferret-fetch/src/robots.rs` | **rewritten** | `spec/robots.md` |
| `ferret-serve/src/errors.rs` | **rewritten** | `spec/serve-errors.md`; 8/8 serve captures still compared |
| `ferret-store/src/url.rs` | **rewritten** | `spec/url-normalisation.md`; the cache keys are unchanged |

## What is still unverified

These were written before the specification practice, and their headers neither claim nor deny an
upstream source. Several of them almost certainly began as translations of a specific TypeScript
module; nothing in the tree records which. They are listed so the question is a task rather than a
surprise:

```
ferret-search/src/engines/{bing,code,crates_io,feeds,papers,wikipedia,duckduckgo,images,json,longtail,refs}.rs
ferret-search/src/{orchestrator,engine,client,score,verticals,fusion}.rs
ferret-fetch/src/{crawl,tier,lib}.rs
ferret-http/src/lib.rs   ferret-tls/src/lib.rs   ferret-config/src/lib.rs
ferret-store/src/{content,migrations,search}.rs
```

The practice that settled the modules above is the one to apply here: write the spec from captures and
observable behaviour, rewrite against it, keep the captures as the acceptance test.

Current counts, from a script over non-test source lines:

| | count |
|---|---|
| non-test source lines under `crates/` | 23,931 |
| modules re-derived from a specification | 31 |
| specification documents in `spec/` | 29 (2,674 lines) |
| modules still declaring an upstream source | **0** |
| modules unverified in either direction | the list above |

## What makes the remainder permissively licensable

The route was stated before the work started, and it was:

1. write `spec/<topic>.md` from captures and observable behaviour (original prose, Apache-2.0);
2. rewrite the module from it, with the captures as the acceptance test;
3. record it in the table above;
4. when the table has no `port` rows left, the implementation may be licensed on its own terms,
   because then it will be its own work.

Steps 1–3 are done for every module that declared an upstream source, and the `port` rows are gone.
Step 4 is done: `LICENSE` is Apache-2.0 and `Cargo.toml` says so.

The two kinds of residue that step 4 does **not** make disappear are both recorded above rather than
argued away:

- the **unverified** modules, whose headers make no claim in either direction;
- the **curated lists** (stopword tables, host blocklists, regex families), where the vocabulary is
  the reference's because no licensed substitute exists for six languages at once.

Whether a table of stopwords is protectable expression at all is a question this file takes a
position on below and does not pretend to settle. A reader who wants the licence to survive that
question should replace them.

## The residual risk, which is not zero

The rewrites are done by someone who has read the original. That is **not** clean-room, and calling
it that would be false. What can be said truthfully:

* the specification was written from **captures and observable behaviour**, not from the source;
* the implementation was written from the specification, with different data structures where the
  old ones existed, and a different decomposition where it made the code better;
* **behaviour** — which is not copyrightable — is deliberately identical, and checked by the
  captures;
* where the old code carried a **defect**, the rewrite fixes it rather than preserving it (see the
  first entry under "Fingerprints" below), which is both better software and less resemblance.

What cannot be said: that the result owes nothing to the original's structure. A reviewer with the
TypeScript in hand will find the same problem solved the same way in places, because it is the same
problem and the natural solution is often one.

## Fingerprints

These are the characteristics that mark a piece of code as copied rather than re-derived — the ones
worth actively removing.

| fingerprint | treatment |
|---|---|
| A bug reproduced on purpose, with a test holding it in place | **fixed.** A rewrite keeps the contract the captures pin and nothing else; a defect is not part of a contract. |
| `Box::leak` in `diff.rs`'s line splitter — leaked the whole document on every call | **fixed.** Replaced with owned normalisation and borrowed slices. |
| A stored value interpreted by falling back to a "sane" default | **fixed.** An unreadable `watch_jobs.status` reported as `active`, which schedules checks against a job nobody understands; it now reports `errored` and stops. |
| An empty `find-similar` answer called its absent top result a "weak match" | **fixed.** `results.first()` unwrapped to `true`, so a request that found nothing appended the weak-match advisory. Capture `f04` carries only the first notice. |
| The thin-cache advisory counted returned results, not cache hits | **fixed.** The count is read from the cache leg, so `limit=2` over five hits no longer reports "Only 2 cache matches". |
| The 503 table named a code nothing in this build produces | **fixed.** `status_for_failure` mapped `browser_engine_unavailable` to 503 while the code this build emits is `browser_unavailable`, so a host with no browser answered **500** instead of 503 — while the OpenAPI document promised the 503 class. The classes now come from `ErrorCode` itself: the machine-failure class for 503, the enum's page-failure class for 502 at the fetch stage, and its caller-error variants for 400. The wire code is turned back into the enum through the enum's own serialisation, so the names have one definition. |
| The truncation threshold was a character count compared against byte offsets | **fixed.** `head.chars().count() * 0.7` was compared with offsets from `rfind`, which are bytes. For non-ASCII text that accepts a boundary much earlier than 70% — the "cut in the first third" case the rule exists to refuse. Both sides are bytes now, and a CJK body pins it. |
| `robots.txt` parsed directives by re-slicing the original line at a lowercase prefix length | **fixed.** Two `strip_prefix … .map(|_| &line[n..])` dances became one `split_once(':')`, which also accepts space around the colon and any case. A group-boundary test was added: a later `User-agent` line ends our group. |
| `health`'s status rule was a match with two identical arms | **fixed.** The doc said a daemon whose browser manager is absent `is down`; the code reported `ready`, and its `match browsers { "not_installed" => "healthy", _ => "healthy" }` could not return anything else. The three probe states now map to three different answers: `ready`/healthy, `not_installed`/healthy (it installs on first use), `not_initialized`/degraded (the manager was never built). |
| The failure-reason parser was a reverse table in another module | **fixed.** `parse_reason` restated the four wire names that `FailureReason::as_str` produces. It is now `FailureReason::from_wire`, beside `as_str`, and a round-trip test walks every variant. |
| The TOML probe converted the whole document to JSON to walk a path | **fixed.** Twenty-five lines of value converter existed because one helper only knew `serde_json::Value`; `toml::Value` navigates its own tables with the same `get`. The converter is gone, and with it a second parser dialect to keep right. |
| The bearer scheme was matched case-sensitively | **fixed.** HTTP auth schemes are case-insensitive, so `Authorization: bearer x` was refused as unauthenticated — a client bug nobody can debug. The scheme is now compared case-insensitively and requires a separator (`Bearerx` is not a credential). |
| `is_loopback_bind` parsed dotted-quads by hand | **fixed.** It accepted `127.0.0.999` and would have to grow with the address family. It now parses an `IpAddr` (bracket-tolerant) and asks it. |
| The body cap was checked after the whole body had been read | **fixed.** `read_capped` collected the entire request body and then compared its length, while its own doc comment claimed the cap "has to stop the transfer, not measure it". A 2 GB upload was fully buffered before being refused. It now checks the size hint, then counts frames as they arrive and stops. |
| A response that could not be built answered `200` | **fixed.** The fallback returned a body with no status change and no content type, which reads as "the tool ran and produced nothing". It is now a logged JSON `500`. |
| `serve` took a `Config` it discarded | **removed.** `let _ = config;` was the only use. |
| `doctor` restated the adapter count as a literal `"22"` | **fixed.** The adapters are wired by the CLI, so the number was a hand-maintained fact this module cannot see. The check now describes the transport and claims no count. |
| The `fixable` rule contradicted the capture | **fixed.** The doc said a `fixable: true` check must carry a command in `fixes`; the captured report has `browser: ok, fixable: true` with an empty `fixes`. The two are different facts — `fixable` is a property of the subsystem, `fixes` is what is wrong now — and the rule is now stated that way, with a test. |
| A written news date was lost when the card had a word before it | **fixed.** `absolute_date` used `?` inside a loop over three-word windows, so "Published Jan 15, 2025" returned `None` from the whole function at the first window. A non-month window now only skips itself. |
| A page opened by `fetch_html` was never closed | **fixed.** A session that outlives one page leaked a renderer per navigation. The page is closed after its content is read. |
| `_status_of` existed only to keep an `EventResponseReceived` import alive | **removed.** A function whose sole purpose is to silence a warning about a value nothing reads is not a placeholder; it is noise with a comment on it. |
| Image order was alphabetical, and the capture proves document order | **fixed.** `images` was a `BTreeSet`; a captured page whose images begin `page-`, `layout-`, `blog-`, `blog-` cannot be sorted. Both arrays are now document order. |
| The module opened with "one parse, three projections" and did three parses | **fixed.** The claim is replaced by what happens and why the third parse is load-bearing. |
| A mount point was detected by substring search over the raw HTML | **fixed.** Read from the DOM, so `id="root"` inside a code sample no longer reads as a shell. |
| The same loopback target was allowed in one spelling and refused in another | **fixed.** `http://127.0.0.1/` was allowed by `fetch` while `http://[::ffff:127.0.0.1]/` was refused, because IPv6 was classified as "some private IPv6". An embedded IPv4 is now unwrapped and classified as itself. |
| Link-local was `metadata` for IPv4 and `private_target` for IPv6 | **fixed.** `fe80::/10` carries instance metadata too; the code is now the same in both families. |
| A stray quote in a cache query matched nothing instead of searching | **fixed.** `foo "bar` was emitted as `foo """bar"`, which FTS5 reads as a broken phrase: the caller saw "no results" when their query had been mangled. An odd number of quotes is now stripped before tokenising. |
| Change detection read the hash, the status and the body in two queries | **fixed.** Read together: an edit between the two would compare a hash against a body it never had. |
| `has_date_bound` was a parameter every caller passed `false` to | **fixed.** A caller who sets `from`/`to` now routes to the news pool, as the reference's `hasDateBound` does. The parameter existed and was named; nothing could make it true. |
| Quoting a compound term sliced the original with offsets from a lowercased copy | **fixed.** Correct only while lowercasing preserves byte length, which it does not — `İ` becomes three bytes. The words are now located in the original string. |
| A CSS selector re-parsed inside a loop inside a loop | **fixed.** `row_only_wraps_table` parsed `"table"` once per cell; the selectors are now parsed once per call. |
| A `meta` content of two spaces treated as a value | **fixed.** Trimmed, and whitespace-only treated as absent — consistent with `title` and `keywords`, and with this mode's "absent means absent" rule. |
| Route handling interleaved with parameter checks, with one copy of the method guard per route | **restructured.** A route is classified once, into a closed enum, then each route decides method → auth → body. |
| A response whose body was JSON and whose `content-type` said `text/plain` | **fixed.** The bare-root 404 now declares what it actually returns. |
| A hand-maintained list restating a fact the code already knows | **removed.** The OpenAPI success schemas were a 100-line table of field names beside the types that produce them; they are now generated from those types. |
| Tests sharing a fixed temp directory | **fixed.** The serve parity suite built every router in `ferret-serve-parity/`, so parallel tests deleted each other's store mid-request — a flake that only appeared when the suite ran as a suite. |
| Three copies of the same five-line error exit | **fixed.** `check_and_record`'s three failure paths share one closure. |
| Curated lists (host blocklists, stopword tables, brand registries, dictionary-host patterns) | **not addressed, and the obvious fix does not exist** — see below. |
| Constant groups (`1500/6000`, `500/50`, `0.6`, `RRF_K`, consensus boosts) | **not yet addressed.** Same reasoning, smaller stakes: a single number is not protectable, a table of them edges toward the protectable. |
| A header naming the upstream file and line range | **removed on rewrite.** A rewritten module's header explains the behaviour, not where the old code lived. |
| Function-level decomposition mirroring the original | **changed where it improves the code.** `diff.rs` went from per-line ops with three copies of the pairing rule to a segment list with one; a rewrite that keeps the original's shape has not been rewritten. |

## The stopword lists: no licensed substitute could be found

The intended move was to keep the behaviour and replace the *source* of the lists with a published one
under a permissive licence. Three candidates were checked on 2026-12-06, and none of them works:

| candidate | state |
|---|---|
| NLTK `nltk_data` stopwords corpus | `index.xml` carries no `license` attribute for the package. NLTK the *software* is Apache-2.0; the corpora carry their own terms, and this one's are undeclared. |
| Snowball `stop.txt` files | Live in the `snowball-website` repo, which has **no** `LICENSE`/`COPYING`. The BSD-3-Clause `COPYING` is in the `snowball` **software** repo, which does not contain the stop lists. |
| Apache Lucene | Apache-2.0 and verifiable, but only an English set (`EnglishAnalyzer.ENGLISH_STOP_WORDS_SET`, ~33 words) exists in-code. No per-language resources were reachable without an authenticated code search. |

So a substitute exists for English and for nothing else among the six languages this needs. Swapping
one language's list would change the off-query judgement asymmetrically, which is worse than leaving
all of them alone.

What is defensible to say, and is recorded here rather than asserted elsewhere: a list of a
language's function words is close to the merger doctrine — the expression is largely *dictated* by
the language, and a different curator would produce nearly the same list. That is an argument, not a
settled position, and it is why these lists are the last thing on the list rather than the first.

The two files involved (`ferret-search/src/off_query.rs`, `ferret-search/src/key_terms.rs`) remain
ports. Their logic will be rewritten; their vocabulary will not be swapped for an equally unlicensed
source, and it will not be quietly re-derived either, because that changes a measured parity number.

`spec/`, `contracts/`, `parity/` and `xtask` were always original: they describe behaviour, capture
it, or generate from it, and none of them has an upstream counterpart.

## Why the language does not settle it

The TypeScript is 80,490 lines in `src/` and this is ~30,800, so this is plainly not a
line-by-line rendering of the whole. But a per-module comparison points the other way: where a
module was in fact ported, the Rust is consistently *larger* — 1.6× for the two removed tools,
because ownership, explicit errors and real types cost lines.

That is the correct picture: byte-level translation is not what happened, and translation is not a
requirement for a derivative work. The parts that were ported are marked, and they are being
replaced one module at a time.
