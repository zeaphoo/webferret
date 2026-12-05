# webferret

A Rust rewrite of [wigolo](https://github.com/KnockOutEZ/wigolo) — local-first web
intelligence for AI agents. **Goal: feature parity first.** The reference
implementation is wigolo 0.3.5 (TypeScript, AGPL-3.0-only); this project is
licensed the same way, so translating its source is permitted.

## Goal, counted

Feature parity with wigolo 0.3.5 — but "parity" only means something if it is a
number, so the goal is stated in things that can be counted on both sides:

| surface | reference | here | what is missing |
|---|---|---|---|
| MCP tools | 10 | **10** | complete: `search`, `fetch`, `extract`, `crawl`, `diff`, `find-similar`, `cache`, `watch`, `research`, `agent` |
| CLI commands | 30 | **17** | `mcp serve search fetch extract crawl diff tools config browser cache watch research agent doctor status verify health`; missing: `init uninstall warmup tune plugin skills auth shutdown daemon` |
| transports | stdio MCP + REST + StreamableHTTP + SSE | **stdio MCP + REST** | `/mcp` and `/sse` are documented 404s: stdio is this build's MCP transport |
| search input | `query: string \| string[]` | **both** | an array fans out and fuses |
| search engines | 22 across 6 verticals | **22**, six verticals | complete; a default install dispatches the reference's default subset |
| fetch rungs | `http → tls → browser` + `reddit_api`, plus a cache tier | **2 + cache** | the `tls` rung is declared and refuses (`tls_tier_unavailable`); `reddit_api` absent |
| storage | SQLite, 10 migrations | **live**: schema applied, cache rung serving | `sqlite-vec` (vector search) not loaded |

And parity has three layers, only two of which this egress can measure:

| layer | judge | now |
|---|---|---|
| **shape** | Rust output satisfies every field/type/presence rule in `contracts/fields.md` | **133/133 captures** |
| **degradation** | both binaries, same moment, same egress: same `status` / `reason` / empty-set behaviour | **13 of 19 fixtures agree**, 6 differ |
| **ranking** | top-N URL overlap on a healthy SERP | deferred — no clean egress exists, not claimed |

Shape parity is green. Degradation parity is measured and failing on one named
origin, with the cause recorded rather than tuned away. Ranking parity is
untestable from a datacenter IP and is therefore not asserted anywhere.

## Where this stands

Three changes are complete and validated; the work is roughly the first fifth of
the surface, and the foundations it rests on are the parts that are hardest to
retrofit:

```
establish-contracts   ✓  contract captured from the reference, generated, guarded
m0-search-fetch-…     ✓  search + fetch end to end, managed browser, config, MCP
m1-engine-sessions    ✓  browser-shaped engine transport (negative result, recorded)
m1a-engine-query-shape ✓ the transport's real defects, found and fixed
m2-storage-cache      ✓ SQLite store, migrations, cache rung, `ferret cache`
m3-intent-verticals   ✓ six pools, the classifier, thirteen engines
m3a-off-query-set     ✓ an answer is judged as a set, not result by result
m3b-array-fanout      ✓ `query: string | string[]`, fused fan-out, error-token and quoted variants
m3c-image-and-longtail ✓ image results, the long-tail three, key-gated engines
m4-extract            ✓ `extract` (metadata/selector/tables), captured before written
m4a-crawl             ✓ `crawl`: BFS/DFS, bounds, robots.txt, link edges
m5-diff               ✓ `diff`: LCS engine, unified/hunks/summary, all 6 captures exact
m5a-find-similar      ✓ `find-similar`: cache + web legs, fused, embeddings declared absent
m6-cache              ✓ `cache`: four verbs, filtered reads, change detection, token budgets
m6a-watch             ✓ `watch`: SSRF guard, job store, lazy scheduler, webhook delivery
m7-research           ✓ `research`: decompose, gate, brief, render — no model claimed
m8-agent              ✓ `agent`: plan, gather, quote, and say no model was involved
m9-ops-verbs          ✓ `status`/`health`/`doctor`/`verify`, and the SSRF guard `fetch` was missing
m9a-rest-serve        ✓ `ferret serve`: the ten tools over REST, one handler behind both surfaces
```

Twelve thousand lines of Rust against the reference's eighty thousand
TypeScript lines. What is real: the wire contract is derived mechanically and
cannot drift unnoticed; two tools work end to end; the browser tier is managed and
revision-pinned; degradation parity is a command you can run. What is absent is
listed in the table above, and the largest absence is storage — no cache means no
`extract`, no `cache`, no `diff`, no `watch`, no incremental `crawl`.

---

## Why this directory exists before any code

"Feature parity" is only meaningful if it is measurable. So the first artifact is
not a design document, it is a **capture of what the reference actually does** —
41 queries (34 fast-tier, 7 full-tier) and 30 URLs run through the real wigolo binary, with the exact wire
output recorded.

Two things fall out of that capture:

1. **The response contract, derived mechanically.** Every field that appeared in
   real output is listed in `contracts/fields.md` with its presence rate and
   type. Anything at 100% presence is a contract obligation; anything below is
   conditional and must be `Option<T>` in Rust. Nothing here was inferred by
   reading source — it is all observed.
2. **The closed value sets.** `contracts/enums.md` lists the 13 fields that are
   genuinely enums rather than strings, with their observed values. These become
   `#[serde(rename_all = "snake_case")]` enums, not `String`.

---

## Layout

```
webferret/
├── Cargo.toml                       workspace
├── rust-toolchain.toml
├── contracts/                       GENERATED — never hand-edited
│   ├── fields.json                    field inventory, per-tool types + presence
│   ├── fields.md                       human-readable contract table
│   ├── enums.md                        the 10 closed value sets
│   └── report.md                       capture statistics + findings
├── parity/
│   ├── fixtures/{queries,urls}.json
│   ├── golden/{search,fetch,extract}/*.json   the raw captures (79 files)
│   ├── capture.mjs                    run the reference over the fixtures
│   └── derive-contract.mjs            golden -> contracts/, with --check
├── crates/
│   ├── ferret-core/                 the wire contract
│   │   ├── src/types/{search,fetch}.rs    generated, then reviewed
│   │   ├── src/types/handwritten.rs       shapes the capture never triggered
│   │   ├── src/{enums,error,tristate,divergences}.rs
│   │   ├── migrations/                    copied verbatim + DIGESTS.txt
│   │   └── tests/{contract,migrations}.rs
│   └── ferret-parity/               the offline shape check
├── xtask/                           codegen + guards (no ferret-core dep)
└── openspec/
```

Two structural decisions worth knowing:

- **`xtask` deliberately does not depend on `ferret-core`.** Otherwise a generated
  file with a compile error would block the generator that fixes it — the
  bootstrap deadlock that appeared on the first run. Codegen and the check live in
  separate packages for that reason.
- **`search` and `fetch` types are not merged.** The capture proved `images[]` is
  a `Vec<String>` in fetch and an object array in search. One shared type would be
  wrong for one of them.

## The binary

```bash
ferret search "rust async runtime" --json          # engines only, no page reads
ferret search "sqlite wal" "postgres replication"  # hedge several phrasings in one call
ferret search "rust async runtime" --force-refresh # ignore a stored answer, ask again
ferret fetch https://example.com --json            # HTTP tier
ferret extract https://example.com --mode metadata # structured data, not prose
ferret extract https://example.com --mode tables   # every data table on the page
ferret crawl https://example.com --max-pages 5      # walk one origin, politely
ferret diff --old "a\nb" --new "a\nc" --json         # what changed, patch-shaped
ferret find-similar "logical replication"          # neighbours, cache then web
ferret fetch https://app.example/ --render-js      # straight to the browser
ferret tools --json                                # tool catalogue + derived schemas
ferret config                                      # the effective configuration
ferret mcp                                         # MCP over stdio
ferret browser list                                # which browser would be used
ferret browser install                             # download Chrome for Testing
ferret cache stats                                 # rows, byte size, capture range
ferret cache info                                  # + schema version, disk bytes, vectors
ferret cache search "wal mode"                     # full-text over cached pages (terms AND-ed)
ferret cache check-changes --url-pattern 'https://postgresql.org/*'   # what moved
ferret cache get https://example.com               # one stored row, markdown and all
ferret cache rm https://example.com                # drop one row
ferret cache purge --expired                       # drop rows past their TTL
```

Exit codes are part of the interface: `0` success, `1` the tool ran and failed,
`2` the invocation was wrong. Under `--json` and under `mcp`, stdout carries
exactly one JSON document or protocol frames — never a log line.

### Configuration

`env > file > default`, prefix `FERRET_`, file at `$FERRET_DATA_DIR/config.toml`
(override with `FERRET_CONFIG`). Every knob:

| variable | default | meaning |
|---|---|---|
| `FERRET_DATA_DIR` | `~/.ferret` | state root; `~` is expanded |
| `FERRET_MAX_RESPONSE_BYTES` | `20971520` | cap on one response body |
| `FERRET_ENGINE_TIMEOUT_MS` | `10000` | per-engine abort |
| `FERRET_POOL_SOFT_DEADLINE_MS` | `3500` | abandon stragglers at this point |
| `FERRET_CHRONIC_DEADLINE_MS` | `1200` | tighter budget for a repeatedly failing engine |
| `FERRET_REST_BASE_MS` | `30000` | base rest after an engine failure; escalates |
| `FERRET_HTTP_TIMEOUT_MS` | `15000` | one HTTP request in the fetch ladder |
| `FERRET_BROWSER_TIMEOUT_MS` | `20000` | one navigation plus the content read |
| `FERRET_BROWSER_SETTLE_MS` | `8000` | **ceiling** on waiting for the DOM to stop changing |
| `FERRET_BROWSER_VERSION` | pinned CfT build | what `browser install` fetches |
| `FERRET_BROWSER_PATH` | unset | explicit browser binary; never probed |
| `FERRET_ENGINES` | all | comma-separated engine allowlist |
| `FERRET_ENGINE_PROFILE` | `chrome149` | TLS/HTTP2/header profile for the engine lane |
| `FERRET_ENGINE_PLATFORM` | `macos` | platform the engine lane claims (**not** the host — measured) |
| `FERRET_BRAVE_API_KEY` | unset | adds `brave` and `brave-image` to their pools |
| `FERRET_GITHUB_TOKEN` | unset | adds `github-code` to the code pool |
| `FERRET_MARGINALIA_API_KEY` | unset | your own Marginalia key instead of the shared one |
| `FERRET_CACHE_ENABLED` | `true` | consult and write the cache at all |
| `FERRET_CACHE_TTL_SEARCH` | `86400` | how long a stored answer set is believed, seconds |
| `FERRET_CACHE_TTL_CONTENT` | `604800` | how long a stored page is believed, seconds |
| `FERRET_USER_AGENT` | `ferret/<version>` | advertised agent |
| `FERRET_LOG` | `info` | `tracing` filter; logs always go to stderr |

### Six pools, chosen by the query

A query is classified first, and the classification picks the pool. This is not
decoration: the engines a `news` query needs have nothing in common with the ones a
`papers` query needs, and dispatching the general pool for both was the last structural
disagreement with the reference.

| vertical | engines (weight) |
|---|---|
| `general` | bing 1.0, duckduckgo 1.0, wikipedia 0.6 |
| `news` | hn-algolia 1.2, lobsters 1.0, bing_news 0.9, duckduckgo 0.9 *(secondary)* |
| `code` | stackoverflow 1.0, devdocs 0.6, duckduckgo 0.8, mdn 0.3, crates-io 0.3 |
| `docs` | mdn 1.2, devdocs 0.8, bing 0.7, duckduckgo 0.7 |
| `papers` | arxiv 1.1, semantic-scholar 1.0, openalex 0.8, dblp 0.7, openreview 0.6 |
| `images` | ddg-image 1.2, plus brave-image with a key |

Three general engines are **opt-in** and never run unless named — mojeek, marginalia and
mwmbl, each measured by the reference as unreliable by default, each running its own index
so each adds an independent signal when asked. Two more exist only with a credential:
`brave` (a Brave key) and `github-code` (a GitHub token, because unauthenticated code search
is rejected rather than limited). Absent is the honest state for a keyless install, and it
is why the reference's own token-free code pool has five engines.

Two names in that table are worth a second look because they are the kind of detail that
costs a debugging session: the news engine is **`bing_news`** (underscore, as its adapter
reports), and `mdn` in the `code` pool is a **secondary at 0.3**, not a primary — a domain
expert's page and a question's accepted answer are not the same kind of evidence.

`mojeek`, `marginalia`, `mwmbl` and `github-code` are listed in the code as
`DECLARED_NOT_BUILT` with their reasons rather than silently missing from a pool, and a
test asserts no pool names an engine this build does not have.

### The engine lane presents a browser — and asks the right question

Engines are queried through `ferret-tls`: a pinned `wreq`/`wreq-util` profile, a
per-engine cookie jar, and warm-up visits to the origin made once per process *before*
any query's budget starts. Page bodies go through the plain `ferret-http` client —
identity matters for a search query and barely at all for retrieving a page, so the
two lanes are separate crates rather than a flag.

Three things turned out to matter, and the first two are not about identity at all:

1. **The query string is part of the contract.** Bing is asked
   `?q=…&setlang=en&form=QBRE`, exactly as the reference asks it. Drop `setlang` and
   the origin localises the answer from its cookies and your IP: a `postgres logical
   replication` search came back as ten results about TikTok in Chinese, under a page
   titled `postgres logical replication - Search`. Measured 10 of 60 results on-topic
   without those parameters, 60 of 60 with them.
2. **Preparation is not query work.** Charging the warm-up visits to the 3.5 s pool
   deadline made the first search of every process get abandoned in flight, reported
   as zero results. It now runs before the clock starts.
3. **A decoy gets one retry.** Bing will sometimes answer with a page that parses
   cleanly and holds ten results about something else. The engine retries once on the
   same session, at most twice in total.

`cargo run -p ferret-search --example bing_probe -- chrome149 macos fresh` is the
maintained diagnostic: it reports parsed and on-topic counts per query, per profile.

The claimed platform is **macOS regardless of the host**. That is a measurement as of
this writing, and it is worth knowing that the measurement it was originally based on
was wrong (it counted CSS class names) and the conclusion survived re-testing by luck.
What the re-test actually showed is that one pinned identity goes stale: the
reference's own engine profile, `chrome_142` on Windows, is currently answered with
decoys 5 times out of 6, while `chrome149` is answered properly.

### Degradation parity is a number

```bash
cargo run -q -p ferret-parity -- live --dry-run          # what would run
cargo run -q -p ferret-parity -- live --out run.md       # run it
```

Runs both binaries over the same fixtures at the same moment and compares what can
be compared fairly. **Asserted**: `status`, `reason`, and that the port invents no
engine the reference does not have. **Reported only**: warning codes, result counts
and URL overlap — on a captcha'd egress those measure the wall, not the port.

Repeated runs tell the truth that single samples cannot: the reference itself
returned results on two of three identical runs of one query, so `--repeat N` takes
a modal verdict per side and reports how stable each was.

Current state, `--repeat 3` over all 19 general fixtures: **13 agree, 6 disagree**.

The six are the residual this egress has, unchanged in kind since `m1a`: two where the
reference's guard fired on a set this port received differently, and four known inversions
where this port answers a query the reference failed. `r02` is the newest and the most
instructive — the quoted-compound variant asks for `"rrf_k"` and finds pages, while the
reference's request for the same thing came back empty.

How the number moved is worth more than the number. From 12 to 13 is not the array path —
the parity harness sends one query per fixture. It is the **error-token variant**: a query
carrying `error[E0499]` now also dispatches `E0499` alone, which is what the reference does,
and several fixtures that disagreed because one side's full-sentence dispatch found nothing
now agree on both `status` and `reason`.

Three of this project's mistakes are on the record rather than smoothed over, because the
only reason the numbers here are worth anything is that they were measured repeatedly:

- The first parity run took one sample per fixture and reported "7/19". A repeated run
  showed the reference itself answering unreliably, so the single sample was measuring
  noise.
- `m1-engine-sessions` blamed the transport and was aimed at the wrong layer; it closed as
  a documented negative result. `m1a` found the real causes.
- `m3-intent-verticals` closed saying three disagreements were "labelling, and ours". The
  per-engine telemetry showed the labels agreed; the real defect was judging results one
  at a time instead of judging an answer. Corrected in `m3a`.

One measured inversion worth knowing: on a nonsense query this port returns a result
the reference does not, because Wikipedia prefix-matched it. Winning by being less
strict is a defect that looks like a success.

### The cache

One SQLite file at `$FERRET_DATA_DIR/cache.db`, holding the reference's schema —
copied, digest-checked, and applied migration by migration in its order. Two tables
are used so far: `url_cache` for page reads and `search_cache` for answer sets.
**A directory is interchangeable with the reference's**: same table and column names,
same `schema_migrations` bookkeeping, same zone-less UTC timestamps.

```
first  ferret fetch https://example.com   → fetch_method: http
second ferret fetch https://example.com   → fetch_method: cache, cached_at: …
```

Two deliberate differences from the reference, both recorded in
`openspec/specs/core/parity/divergences.md`:

- **An empty answer is not stored** (D-4). An empty set is indistinguishable from
  "every engine was blocked right now" — 41% of the baseline capture — and caching it
  would serve a transient block from storage for a whole TTL.
- **The CLI caches where the reference's CLI does not** (D-1). Its one-shot path never
  opens the database, so `wigolo search` always dispatches; `ferret search` answers the
  second identical query from storage. Anything comparing the two must pass
  `--force-refresh` to both — the parity harness does.

A cached answer replays with its status **recomputed**, not restored, which is what the
reference does too: its cache hit has no engine telemetry, so a run that was `partial`
when captured comes back `ok`. The port stores what the reference stores, no more, so
that a shared directory stays readable in both directions.

Run offline: the store, the migrations, the URL normalizer and the timestamps all have
unit tests, and `cargo test -p ferret-fetch --test cache -- --ignored` exercises the
rung over a real page.

### `research` returns evidence, and says it is not an answer

```
ferret research "what is a bloom filter" --depth quick
```

Four question shapes (comparison, how-to, concept, general) become sub-queries; the original
phrasing always leads, because the templates rewrite the question and drop specific terms doing it.
Results are merged **on URL** and re-ranked by how many engines independently vouched for a page —
not by search's reciprocal-rank fusion, because "do the engines agree" and "what order were they in"
are different questions.

Then three gates, each of which reports what it dropped in `rejected_sources`: URL shape (a homepage
or a SERP is not a source), the score floor (inert here — see below), and content that is *both*
thin and off-topic. The content gate fails open: mediocre sources beat no sources.

What comes back is a **brief**, not an essay — topics, a quoted highlight per source, one finding
per source with its index, phrases two sources share, the gaps nobody covered. Every `[n]` resolves
to a line in `### Sources` or is absent.

**No language model is involved**, and the wire says so: `sampling_supported: false`. The
reference's ladder is host-LLM sampling → local model → deterministic brief; this build has the
third rung, which is what the reference produces for any MCP client without sampling.

Two honest consequences:

- **The score floor can never fire.** It rejects `score < 0`, which only a cross-encoder's logits
  reach. Scores here are rank-derived. The reference's own keyless path behaves identically — it is
  the reranker's absence, not a divergence.
- **On this host the sources are junk in both implementations.** Every captured research run
  returned location spam, because the engines answer a datacenter egress that way. Research is
  where that hurts most: there is no off-query set test in this path, in either implementation.

### `agent` gathers, and says who did not write the answer

```
ferret agent "what is a bloom filter" --max-pages 2
```

The reference's tenth tool is the one that most needs a language model, and its ladder is: your LLM
key, then the MCP client's own model, then a local model, then a deterministic listing of what was
gathered. This build has the fourth rung.

That rung is not a stub — it is the reference's own fallback, the answer it gives any MCP client
without sampling. What matters is not the absence of a model but not impersonating one, so the
response says `sampling_supported: false` and the result opens with the reference's own
`## Results:` heading. You can tell prose a model composed from prose a program assembled.

What it actually does is decide work without a model: content words, the halves of a long question,
adjacent word pairs, the rare words, plus every URL you typed. Then it searches, merges results **on
URL**, re-ranks them with the reference's own brand-collision multipliers — `next.co.uk` scoring a
`next.js` query is a real capture, not a hypothetical — fetches within budget, and quotes one passage
per source with a citation id derived from the URL and offset.

Three refusals worth knowing, all of them deliberate:

- **`schema`** returns free text plus a `warning` naming `extract --mode schema`. The grid matcher
  behind structured extraction is not ported, and a typed object that does not match the schema is
  worse than prose that says so.
- **`citation_format` other than `numbered`** is refused by name. Rendering numbered citations under
  `anthropic_tags` would misreport which style you received.
- **`max_pages` over 100** is refused, not clamped: if you asked for 500 you should learn you got
  three.

### `ferret serve` puts the same ten tools on a port

```
ferret serve --port 0            # prints the URL it bound
curl -s localhost:PORT/v1/tools | jq
curl -s -XPOST localhost:PORT/v1/diff -d '{"old":{"markdown":"a\nb"},"new":{"markdown":"a\nB"}}'
```

REST only. `/mcp` and `/sse` are 404s that say so, at the route and in the startup log — this build's
MCP transport is stdio, and a route answering a *different* protocol under the same name would look
like it worked.

The load-bearing part is not the HTTP layer, it is that **one handler sits behind both surfaces**. The
ten tool bodies moved out of their `#[tool]` methods into functions that return a value and "is this a
failure"; MCP renders that into a content block, REST into a status and a body. A second copy for REST
is how the same request comes to mean two things depending on which port it arrived at.

So `/v1/diff` returns byte-for-byte what the reference returns for the same inputs, and a failed
`search` is a 502 whose body still carries `results`, `reason` and `engine_telemetry` — the status
tables key on exact codes, never on whether a sentence happens to contain "timeout".

REST is also **testable without a socket**: the router is a function from (method, path, headers, body)
to (status, headers, body), so the ten captured reference requests are replayed offline. No port, no
flake, and the diff body compared value for value.

Exposed? `ferret serve --host 0.0.0.0` refuses to start without `FERRET_API_TOKEN` or
`--allow-unauthenticated`, naming both. Nobody reads startup warnings, and a daemon that learns it was
exposed from a security advisory was exposed.

### Four commands that answer questions about the install, not the web

```
ferret status     # what this machine can do
ferret doctor     # what is broken, and the command that fixes it
ferret verify     # does the whole path work: search → fetch → extract → wiring
ferret health     # is a daemon alive (leave 1 when it is not)
```

The rule they share: **an absent capability says so**. There is no search sidecar, no cross-encoder
and no embedding model in this build, and each reports `missing` or `skipped` with a reason rather
than borrowing the reference's `ok`. A status screen that reads better than the install is the one
thing an ops command must not produce.

`verify`'s exit code is the contract — `1` only on a hard failure, and `skipped` counts as passing, so
a machine without a browser still verifies. `synthesis` is `skipped`, not `fail`, because there is no
LLM here to synthesise with; a `fail` would send you to fix something that does not exist.

Prose goes to stderr, so `ferret status --json | jq` works.

### And the SSRF guard `fetch` never had

Found while writing the resolved-address guard: `fetch http://metadata.google.internal/` went to the
network. The guards had lived in `watch` since `m6a-watch` — a persisted job is a standing promise —
and nobody noticed the tool whose whole job is fetching a URL had none.

Two guards now run before the socket opens:

- **by name**, the literal guard: metadata aliases, link-local (always), RFC 1918 unless
  `FERRET_FETCH_ALLOW_PRIVATE=1`, loopback allowed because a local dev server is the documented case;
- **by address**, after resolution: every returned address back through the same guard, so a public
  name pointing at `169.254.169.254` is caught. That is the static-record bypass behind most
  instance-metadata credential theft.

Not covered, and named in the code rather than implied: redirect hops (the HTTP client follows them
where there is no hook) and DNS rebinding (the socket is not pinned to the validated address, which
the reference does do). A guard that claimed otherwise would be worse than the gap.

### `watch` keeps a promise to look again

```
ferret watch add https://example.com/changelog --interval 3600
  job 9fce2747…  active, every 3600s, never checked
  note: jobs run while `ferret mcp` (or a long-lived agent session) is active

ferret watch run 9fce2747…      # baseline: changed false, hash recorded
ferret watch run 9fce2747…      # unchanged: same hash
```

**There is no daemon.** A job's check runs when you ask, or when any *other* tool call notices the
job is overdue — the reference's lazy-execution model, with its caveat on every mutation so a
write cannot look like a silent no-op.

**The id is a fingerprint**: `sha256(url \0 interval \0 selector)`, NUL-separated and hashed.
Both halves matter and neither is visible in a terminal — a space instead of the NUL, or the raw
string instead of its hash, gives a *different* id, so a shared table would hold two rows for one
watched URL. Found by pointing the reference at a table this port had written.

**A watched URL is guarded before it is persisted.** Loopback, RFC 1918, link-local (where cloud
metadata lives), CGN and every spelling of a private IPv6 are refused — because unlike `fetch`,
this URL gets re-fetched on a schedule forever without anyone asking again. The guard runs twice:
at registration and at check time, so a policy that tightens is not grandfathered out.

**A 404 is a check that ran, not a failed check.** A watched page that goes away is the single
most important thing a watch can report, and this port's first version called it an error. What
came back gets hashed, whatever status carried it.

The two guards (`http(s)`-only, strict for `watch`, loopback-exempt for `fetch`/`crawl`) live in
one file with a test asserting they differ on *exactly* loopback — the failure mode of two
policies is that they stop differing where they should.

### The cache is a tool, not just a rung in front of `fetch`

Four verbs in the reference's precedence — change check, stats, clear, read — and one flag
namespace shared by all of them.

```
ferret cache stats --json
  {"stats": {"total_urls": 51, "total_size_mb": 10.623989,
             "oldest": "2026-12-03 14:40:04", "newest": "2026-12-05 10:06:11"}}

ferret cache search postgresql --url-pattern 'https://www.postgresql.org/*'
  (nothing)          ← normalizeUrl strips `www.`, so the pattern names a URL that does not exist
ferret cache search postgresql --url-pattern 'https://postgresql.org/*'
  two rows
```

**A read's terms are AND-ed** — `postgres replication` finds pages containing both. That is the
opposite of `find-similar`, which OR-s its key terms on purpose; both go through one sanitizer,
as in the reference, and an OR-joined string passes through it untouched.

**A query that cannot run is an error, not an empty answer.** `cache search "AND OR"` returns
`fts5: syntax error near "AND"` — the database's own sentence — because `results: []` would
report "the cache has nothing" about a query that never ran.

**`max_tokens_out` is measured in real cl100k tokens**, not a four-characters-per-token guess that
is wrong by a third on markdown. The cut prefers a sentence boundary, then a paragraph, then a
heading — each only past 70% of the budget, because tidiness is not worth discarding what the
caller paid for. Rows past the budget keep their URL and title with an empty body rather than
disappearing.

**`--check-changes` re-fetches and compares body *and* status**: a 200 that becomes a 404 with an
identical body is a change. This works in `ferret` and does not work in the reference's CLI, which
calls its own handler without a router (D-5).

Against the reference's own database, eight of the nine read-side captures reproduce **byte for
byte** — which says something stronger than shape parity: two implementations read one directory
identically.

### `find-similar` fuses two legs and names the missing one

Full-text over the local cache, fused by reciprocal rank with a web search. The reference has a
third leg — embeddings — and no model ships here, so `embedding_available` is false and
`cold_start` opens by saying so. That is what the reference reports when its index is empty, too;
the difference is declared rather than hidden.

```
ferret find-similar "logical replication" --no-web --json
  method: fts5   cache_hits: 2   embedding_available: false
  results: [cache | 0.01639 | postgresql.org/…/logical-replication.html | fts5_rank 1]
```

**`relevance_score` is the raw fused score**, so a single top hit is `1/61 ≈ 0.0164` and not
`1.0`. Search's RRF normalises by the maximum; this one deliberately does not, because a caller
asking "how similar" needs the absolute signal, and normalising is how a weak match comes to look
like a strong one.

A URL seed contributes its key terms and is then excluded — the seed page is always its own best
match, which is true and useless.

### `diff` is a format, not a summary

`@@ -1,3 +1,4 @@` with two lines of context is what `patch` consumes; "roughly what
changed" is not something anyone can apply. So the engine is the reference's, function for
function, and **all six captures reproduce byte for byte** — the only parity comparison in
this project that needs no network, because the fixtures carry their own inputs.

```
ferret diff --old $'line one\nline two' --new $'line one\nline TWO' --json
  unified_diff: "--- old\n+++ new\n@@ -1,2 +1,2 @@\n line one\n-line two\n+line TWO"
  summary:      {added_lines: 0, removed_lines: 0, modified_lines: 1, total_changed_chars: 16}
```

Three behaviours look like inconsistencies and are the reference's, kept on purpose:
`granularity` changes how hunks are computed but not how the unified diff is rendered;
`total_changed_chars` counts both sides of a change; and an identical pair answers
`changed: false` with **no diff key at all** rather than an empty string.

`granularity: section` and the 5000-line cap are not implemented and say so.

### `crawl` walks one origin, and asks first

Breadth- or depth-first from a seed, bounded by `max_depth` (default 2) and `max_pages`
(default 20), same-origin only, `robots.txt` respected by default with per-host
`Crawl-delay` honoured. Link edges are reported when asked for.

**Politeness is not deferred.** A crawler that ignores `robots.txt` is not an incomplete
crawler, it is a rude one. The precedence rule is the reference's: the longest matching
`Disallow`/`Allow` wins, `Allow` wins a tie, and only the `User-agent: *` block counts.

**Not ported**: sitemaps (`strategy: sitemap|map|auto`), conditional requests, per-page
`evidence[]`, and token budgets. Each names itself rather than answering with fewer pages
and no indication that it did.

### `extract` reads the page, not the prose

Three modes, and the first tool in this project whose contract was **captured before it was
written** — 8 real runs of the reference over metadata, tables and selectors, with the
contract derived from those and the shape check extended to cover them.

```
ferret extract https://example.com --mode metadata --json
  {"data": {"title": "Example Domain"}, "mode": "metadata", "source_url": "https://example.com/"}
```

Seven of the eight captured extractions reproduce byte for byte on a re-read
(`cargo test -p ferret-fetch --test extract_parity -- --ignored`).

`mode: tables` is where the care is. A `tables` call on Wikipedia used to return the navbox
("Cite this page | Wikidata item") instead of the article's real tables, so chrome tables
are filtered by class and role; a table inside a cell is extracted once rather than twice;
a row that exists only to hold a nested table is dropped; and a single-column table of long
cells is treated as layout rather than data.

**Three modes of six.** `schema`, `structured` and `brand` answer with a notice naming
themselves and the modes that do work — a `schema` call answered with metadata would be a
wrong shape wearing the right name. The table *salvage* heuristics (rank-ordinal listings,
interleaved records) are also not ported, recorded rather than approximated.

### Images are a second result shape

An image result is not a page. Its `url` is the page the picture was found on,
`image_url` is the asset, `thumbnail_url` is a preview, and `width`/`height` describe the
asset — both or neither, because one number cannot drive layout. `images[]` is built from
the results that carry an asset, and always present for `category: images`, where the image
data is the payload rather than an extra.

```
ferret search "red panda" --category images --json
  images: 10   each { url, source_url, thumbnail_url, width, height, title }
```

`ddg-image` is the one engine that must go over the **plain** client, and that is a
measurement rather than an oversight: the vqd bootstrap page and `i.js` answered 4 of 4
queries on a plain request, while every browser identity tried on an engine session got a
202 challenge from `i.js`. "What a real browser does" is a property of the pair
(client, origin), not of the client.

### One query or many, and one query asked twice

`query` takes a string or a list. A list is "hedge these phrasings at once": every selected
engine is asked every query, concurrently, and the ranked lists are fused by reciprocal
rank — one call, no extra wall time.

```
ferret search "sqlite wal mode" "postgres logical replication" --json
  query:            "sqlite wal mode | postgres logical replication"
  queries_executed: ["sqlite wal mode", "postgres logical replication"]
```

A **single** query may also be asked more than once, when its shape warrants it, and that
is where most of the value is:

| variant | fires on | why |
|---|---|---|
| bare error token | `error[E0499] cannot borrow as mutable` → also asks `E0499` | engines answer the atomic token with the fix and the sentence with blog posts |
| quoted compound | `sqlite-vec index size` → also asks `"sqlite-vec" index size` | engines drop the hyphen and search `sqlite` |
| entity / brand collision | *not ported* — needs the collision detector, arrives with `find-similar` |

Bounded at two extra dispatches, suppressed when identical to the original, and reported in
`query_understanding.rewrites` so an auto-fired variant is never mistaken for the caller's
input. An array call gets none: the caller already supplied their variants.

Telemetry is aggregated across dispatches the reference's way — latencies and counts summed
per engine, an error in any dispatch marking the engine errored, and `engines_used` derived
from results that survived fusion rather than from engines that fired.

### An answer is judged as a set

An engine's results are kept or dropped **together**, by asking whether the answer as a
whole is about the query — not by filtering each result against the query text. The
reference's rule, ported clause for clause: a set is incoherent when fewer than a fifth of
its results touch the query and none of the first three do, with fewer than three results
never judged at all.

The difference is not academic. `error[E0499] cannot borrow as mutable` against ten real
Stack Overflow pages about a borrow error: none of them repeats the literal query text, so
a per-result filter discarded all ten and reported "the engines had nothing". Judged as a
set, the top three touch the query and all ten stay.

Making it usable on real text is most of the work: stopwords in six languages, character
bigrams for Han/kana/Hangul/Thai (no spaces to split on), numeronyms (`k8s` means
Kubernetes), one inserted/deleted/transposed letter tolerated but never a substituted one
(`react`/`reach` are different words), hyphenated compounds matched joined, and the URL
counted as text because the answer is often in the path.

`is_decoy` — the question the adapter asks before retrying an engine — uses the same set
test. It did not, and the consequence was a bug worth recording: ten real Stack Overflow
pages were judged a decoy, the adapter retried, got an empty page, and replaced the good
answer with it.

### The browser is managed

Two sources only: a build `ferret browser install` downloaded, or a path you set
in `FERRET_BROWSER_PATH`. The system's own Chrome is **not** probed.

That is deliberate and it is what the reference does. A host browser of an
unexpected revision looks installed, so the tier reports itself ready, and the
failure appears later as either an unexplained launch error or an auto-install
attempt inside a request. Measured first-hand while capturing the baseline:
Playwright pinned chromium 1223, the host carried 1234, the tier went silently
unavailable, and the next full-tier search hung past 120 s installing 175 MB.

Chrome for Testing is used rather than Playwright's CDN because they are the same
thing — a Playwright-installed chromium reports `Google Chrome for Testing
151.0.7922.34` — and the official endpoint removes a Node dependency.

No stealth or anti-detect browser ships with this project. See
`openspec/config.yaml` → Browser policy for the decision and its reasoning.

## Running it

```bash
# Full verification — runs offline, no network, no browser, no model
cargo test --workspace                 # 370 tests
cargo run -q -p ferret-parity -- check # shape parity over all 79 captures
node parity/derive-contract.mjs --check # contracts/ is reproducible

# Regenerate the type skeleton after a contract change
node parity/derive-contract.mjs        # golden -> contracts/
cargo run -q -p xtask --bin gen-types  # contracts/ -> crates/ferret-core/src/types/

# Re-capture the reference (needs network + the pinned browser)
node parity/capture.mjs --tool all --fresh
```

**`contracts/` is never hand-edited.** The derivation script owns it, and
`--check` fails the build when a file stops matching what a fresh derivation
produces. Corrections that belong in the types go into the generator's
`TYPE_OVERRIDES` / `FORCE_OPTIONAL` / `EXACT_TYPES` tables instead, so that
regenerating does not discard them.

### Prerequisites that cost time if missed

- **Playwright chromium 1223.** wigolo 0.3.5 pins that exact revision. A newer
  host browser makes the browser tier silently unavailable and full-tier
  searches hang trying to auto-install mid-call. Install it with:
  `node <wigolo>/node_modules/playwright-core/cli.js install chromium`
- **`better-sqlite3` native binding.** A stale npx cache ships without it; run
  `npm rebuild` in that package directory.
- **Node ≥ 22** (the reference is ESM + top-level native modules).

---

## What the baseline already told us

Full detail in `contracts/report.md`; the six that change how the port is built:

| # | Finding | Consequence for the Rust port |
|---|---|---|
| 1 | CLI emits `warning`; MCP renames it to `notice`; `format=stream_answer` reshapes to `{stream, ...}` | Three projections of one payload. Model them explicitly; do not treat "the JSON" as one thing |
| 2 | `evidence_score.components.cross_encoder` exists only on the `full` tier | `Option<f32>` with an exact presence condition, or fast-tier output fails to deserialise |
| 3 | `--force-refresh` on a cold cache pushes fast-tier latency from ~2s to ~11.5s | Systematic engine pacing/breaker behaviour, not noise. Decide: copy or fix |
| 4 | Page bodies are never cached on `search` in the one-shot CLI (`Database not initialized`) | A reference bug. Do not port; record as a deliberate divergence |
| 5 | The browser tier is revision-pinned; it auto-installs mid-request when missing | Pin the revision; fail fast with `browser_unavailable` instead of installing during a call |
| 6 | DuckDuckGo: 0 successes in 36 attempts from this host; Bing carries the pool | Engine health and pacing are load-bearing, not decorative |

### Caveat on this capture

41% of search runs returned zero results because this host egresses from a
datacenter IP and DuckDuckGo serves a captcha. This is **accepted as the
standing baseline** — no clean-egress host is available, so the capture is not
going to be repeated under better conditions anytime soon.

That does not block the port, because parity decomposes into three layers:

| layer | needs network | judge | status |
|---|---|---|---|
| **Shape parity** | no | Rust output satisfies every field/type/presence rule in `contracts/fields.md`; error codes fall in the same enum | available now |
| **Degradation parity** | yes | both runtimes, same moment, same egress: do they report the same `status` / `reason` / `engine_warnings` / empty-set behaviour? | available now |
| **Ranking parity** | yes | top-N URL overlap | measurable only under degraded conditions until a clean egress exists |

Degradation parity is the more honest of the two network-dependent layers: on a
captcha'd IP both implementations face the same wall, so "does the port degrade
the same way" is a fair comparison. "Does it rank the same on a healthy SERP" is
the one question this environment cannot answer, and it is deferred rather than
faked.

A note on scope: only the **CLI** surface has been captured. The MCP projection
(`warning` → `notice`) is documented from source in finding 1 but is not
yet verified against a live MCP session. That verification is deferred; the
Rust MCP layer will initially be built from the documented projection and
tightened once it can be compared against a real client.

---

## The OpenSpec layer

The plan is `openspec` change-by-change, not one upfront specification. Each
change carries four artifacts — `proposal.md` (why, and what is out of scope),
`design.md` (decisions with their reasoning), `specs/` (what the capability
promises) and `tasks.md` (tracked work) — and is validated by `openspec validate`
before it is archived.

```
openspec/
├── config.yaml                  project constitution — objectives + stage ledger
├── specs/                       the standing contract; archived changes land here
│   ├── core/{response-contract,cache-semantics,parity,surfaces}/
│   └── {search,fetch}/…         orchestration, engine-sessions, tiers
└── changes/
    └── archive/2026-12-04-{establish-contracts,m0-search-fetch-surfaces,
                            m1-engine-sessions}/
```

A change is allowed to close on a negative result, and `m1-engine-sessions` did:
its acceptance number did not move, so the measurement, the mistake in the
instrument and the corrected design decision were written into `design.md` instead
of the code being quietly tuned until the number looked better.

### What `establish-contracts` decides

| decision | consequence |
|---|---|
| D2 conditional fields are `Option<T>` + `skip_serializing_if`, never `null` | the wire has absent keys, so `null` would itself be a format change |
| D3 two failure shapes: `ErrorCode` + `StageEnvelope` for MCP, the payload itself with prose `error` for the CLI | the wire has no wrapper type, so modelling one would invent a distinction callers cannot see |
| D4 strict deserialization, no catch-all | an unknown field must break the build, not slip through |
| D5 round-trip against golden + presence assertions | catches a renamed field with the same type, which a schema comparison would miss |
| D6 numeric types follow the observed domain | `u16` for `http_status`, `u64` for `*_ms`, `f64` wherever the capture saw both `1` and `0.83` |
| D8 divergences are data, not comments | the check reports "known divergence" instead of failing silently |
| D9 a three-state field gets `TriState`, not `Option<Option<T>>` | serde maps `null` to the outer `None`, so `Option<Option<_>>` cannot tell absent from null — which is exactly the distinction `solve_method` carries |

## What was measured, and what it cost

Findings that changed the design rather than merely informing it:

1. **A real browser passes a soft block; a spoofed user agent does not.** Against
   Bing from a datacenter IP: `curl` with a Chrome UA and warmed cookies returned
   unrelated pages; Chrome for Testing with a `HeadlessChrome` UA returned the
   right ones. The deciding variable was the engine, not the UA string.
2. **Waiting for a rendered page is polling, not sleeping.** 1.2 s of fixed sleep
   gave 3 222 characters of navigation chrome; a stability poll gave 6 705.
3. **`Path::starts_with` does not resolve `..`.** The first version of the archive
   extraction guard was wrong and the zip-slip test said so.
4. **A user agent without a contact URL is refused.** Wikimedia's edge answered
   `403` to `ferret/0.1.0 (webferret)` and `200` to `ferret/0.1.0
   (https://github.com/… )`. The answer to a UA policy is a compliant UA, not a
   spoofed one — so the default agent carries a URL.
5. **`opensearch` is a title-prefix match, not full-text search.** Wikipedia is
   silent for most natural-language queries and decisive for short brand ones. That
   is why its weight is 0.6 and not 1.0.
6. **The search lane and the fetch lane are unstuck by different things.** fetch
   needs a real engine; search needs TLS/HTTP2 impersonation plus a warm-up request.
   The first live parity run is what separated the two.

### The change sequence

Reordered once already: the original plan put storage in `m1`, but the first live
parity run showed the engine lane was failing for a transport reason, not a
storage one, and measuring a fix before building eight tools on top of an unmeasured
core is cheaper than the reverse.

| # | change | scope | state |
|---|---|---|---|
| 1 | `establish-contracts` | types, error projections, shape-parity harness | ✓ |
| 2 | `m0-search-fetch-surfaces` | workspace, config, `search` over the keyless pool, three-rung `fetch`, managed browser, MCP + CLI | ✓ |
| 3 | `m1-engine-sessions` | browser-shaped engine transport: pinned TLS profile, per-engine jar, warm-up | ✓ (acceptance unmet) |
| 3a | `m1a-engine-query-shape` | the query string, preparation outside the query budget, decoy retry | ✓ |
| 4 | `m2-storage-cache` | SQLite store, migrations run, cache rung live, `ferret cache` | ✓ |
| 5 | `m3-intent-verticals` | classifier ported, six pools, thirteen engines | ✓ |
| 5a | `m3a-off-query-set` | an engine's answer judged as a set | ✓ |


| 6 | `m4-extract` | `extract` with three modes, contract captured first | ✓ |
| 6a | `m4a-crawl` | `crawl`: BFS/DFS, bounds, robots.txt, link edges | ✓ |
| 7 | `m5-diff` | the diff engine, captured and compared offline | ✓ |
| 7a | `m5a-find-similar` | two of three legs, fused, embeddings declared absent | ✓ |
| 7b | `m6-cache` | four verbs, filtered reads, change detection, token budgets | ✓ |
| 7c | `m6a-watch` | SSRF guard, job store, lazy scheduler, webhook delivery | ✓ |
| 8a | `m7-research` | decompose, gate, brief, render — no model claimed | ✓ |
| 9 | `m8-agent` | plan, gather, quote — the ladder's third rung, named | ✓ |
| 10 | `m9-ops-verbs` | `status`/`health`/`doctor`/`verify`; fetch's missing SSRF guard | ✓ |
| 11 | `m9a-rest-serve` | the ten tools over REST, one handler behind both surfaces | ✓ |
| 8 | `m6-research-agent` | `research`, `agent` | |
| 9 | `m7-serve-ops` | REST `serve`, SSRF policy, scheduler, `doctor`/`status`/`verify`/`tune` | |

Ordering principle: **the unmeasured thing moves up.** Storage is next not because
it is the largest gap but because nine of the remaining behaviours are invisible
until a cache exists to compare against.
