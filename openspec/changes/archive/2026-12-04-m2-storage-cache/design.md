# Design

## D1 — `rusqlite` with bundled SQLite, verified before committing to it

The reference uses `better-sqlite3`, which links the system's SQLite. A Rust build
that depends on a host SQLite gets whatever FTS5 the host happens to have, and a cache
directory that is *almost* interchangeable is worse than one that clearly is not.

`rusqlite` 0.39 with the `bundled` feature compiles SQLite in with FTS5 enabled. That
was checked before anything was built on it — an in-memory `CREATE VIRTUAL TABLE … USING
fts5` plus a `MATCH` query, in a throwaway crate — because the whole schema depends on
FTS5 and finding out at migration time would be the wrong time.

Cost: a longer first build and a copy of SQLite inside the binary. Accepted, for a
version that cannot drift from the host.

## D2 — migrations are applied from the contract, in order, and recorded

`crates/ferret-core/migrations/` is the verbatim copy with digests, and it stays the
single source: `ferret-store` embeds the ten files with `include_str!` and runs them
through a runner modelled on the reference's.

Bookkeeping matches the reference's table exactly — `schema_migrations(name TEXT
PRIMARY KEY, applied_at INTEGER NOT NULL)` with `Date.now()`-style milliseconds — so a
directory written by either implementation is readable by the other. The base schema
runs first and unconditionally (it is `CREATE TABLE IF NOT EXISTS` throughout, as in
the reference, which issues it on every open rather than treating it as a version).

Migration `001-sqlite-vec.sql` declares `requiresVec` and is skipped when the extension
is unavailable. Skipped is not failed: the reference does the same, and FTS5-only flows
must still work.

## D3 — the cache is keyed the reference's way, including its quirks

`normalize_url` is ported line for line: lowercase scheme and host, strip a leading
`www.`, drop tracking parameters and anything `utm_`-prefixed, sort the remaining query
parameters, strip a trailing slash from a non-root path or a bare origin. The URL and
the normalized URL are both stored, and the unique index is on the normalized form, so
two spellings of one page are one row.

Two quirks are kept on purpose because they are observable:

- **Search keys are the lowercased trimmed query, hashed with SHA-256.** A caller that
  sends `Rust  Async` gets the same row as one that sends `rust async`.
- **Timestamps are zone-less UTC**, `YYYY-MM-DD HH:MM:SS`, because that is what the
  reference writes and SQLite's `datetime('now')` produces. The reference has a
  function whose entire job is re-attaching the `Z` before parsing, and it comments
  that skipping that step shifts every expiry by the host's UTC offset. This port
  writes the same format and parses it the same way, with a test for the round trip.

## D3a — the stored answer carries no verdict, and that was a correction

The first version of `search_cache` stored the run's status and reason inside the
`results` column as a small envelope. A test caught what that means: the reference
parses `results` as a bare array of items, so an envelope would make a shared directory
unreadable. Nor can the verdict move to a new column without the same problem in
reverse.

So the column holds the bare array, and there is no stored status. This matches what the
reference actually does on a cache hit: its engine telemetry is absent, so it recomputes
the status from the results it served, and a run that was `partial` when captured replays
as `ok`. The spec requirement "A cached answer keeps its reported status" was written
into this change, then deleted: it was a better idea than the reference, and better ideas
are not what a parity port is for. The consequence — a replay looks healthier than the
capture was — is recorded here so that nobody later "fixes" it in one implementation and
not the other.

## D3b — two normalisation quirks that a test found and the port keeps

Both came out of writing the equivalence tests, and both are the reference's behaviour
rather than mine:

- **A trailing slash before a query string survives.** The rule looks at the end of the
  serialized URL, which with a query present is the last parameter's value. So
  `/Path/?a=1` and `/Path?a=1` are two rows. Tested and kept.
- **Inner whitespace is significant.** The key is the lowercased *trimmed* query, so
  `rust  async` and `rust async` are different keys. Wrong in the safe direction: a miss
  costs a search, a wrong hit costs a wrong answer.

## D4 — a machine failure is never cached

The distinction is already in `ferret-core`: a machine failure is "this host could not
do it" (`browser_unavailable`, `tls_tier_unavailable`, no model) and a page failure is
"this page did not answer" (`http_error`, `not_found`, `blocked`, `timeout`). Only a
successful read is written.

A page failure is not written either, with one exception that the reference has and the
contract encodes: an anti-bot `403` body *is* captured, because re-fetching it costs a
blocked request and it may be the only thing the origin will ever say. This change does
not add that path — it arrives with the clearance work — so the rule is simply
"successes only", and the code says so rather than leaving it implicit.

## D5 — the port caches on the CLI path where the reference does not

The baseline capture found that `webferret search` never opens the database in its
one-shot CLI, so its search cache is dead there and page bodies read during a search are
never stored (`Database not initialized`). Divergence D-4 in
`openspec/specs/core/parity/divergences.md` already records the decision: do not port
the bug.

Consequence, and it needs stating because it makes the two binaries differ in wall
time: `ferret search` caches where `webferret search` does not. The parity harness must
therefore force both past their caches, which is why `--force-refresh` is part of this
change rather than a later convenience.

The alternative — reproduce the bug so the harness has less to do — was rejected. The
MCP path is where the reference is used, and its MCP path caches. Porting the CLI's
broken half would make the port wrong in the place that matters in order to make a
measurement script simpler.

## D6 — `ferret cache` is an inspector, not the `cache` tool

`ferret cache stats | ls | get | query | rm | purge` operates on the store directly.
It is deliberately not the MCP `cache` tool, which is a search over cached content with
change detection — a different thing that needs `m5`'s machinery.

The inspector exists because the first thing anyone does with a cache is ask why a page
was not served from it, and the answer is a row, a TTL and a timestamp.

## D7 — TTLs follow the reference and are configurable

`FERRET_CACHE_TTL_SEARCH` defaults to 86400 s and `FERRET_CACHE_TTL_CONTENT` to
604800 s, matching `CACHE_TTL_SEARCH`/`CACHE_TTL_CONTENT`. `FERRET_CACHE_ENABLED`
defaults to on. A stale row beyond its TTL is a miss; the reference's
`staleMaxSeconds` window is not ported because nothing in this change needs a stale
read (it exists for `mode: "cache"`, which is fetch-tier work).

## D8 — the store is opened lazily and closed by the caller

`ferret-store::Store` is a plain struct wrapping a `Connection`, opened by whichever
command needs it and dropped at the end. No global, no `once_cell` singleton.

The reference uses a module-level singleton with a process-exit hook, and its own
comments explain why: a native destructor race between the SQLite binding and the
vector extension. This port has no vector extension and no singleton, so it has no such
race to guard against. If vector search arrives later, the hook arrives with it.

One thing is deliberately global: **nothing**. Two commands in one process (an MCP
session) share a `Store` held by the server struct, which is the same shape without the
hidden state.

## What the work cost, and what the tests caught

Five corrections came out of writing the tests rather than out of writing the code:

1. **A JSON envelope in `results` would have broken interchange.** Caught by
   `a_search_answer_round_trips`. See D3a.
2. **Two normalisation quirks were mine, not the reference's.** Caught by the
   equivalence tests. See D3b.
3. **`009-content-completeness` does not exist as a file.** The registry in
   `runner.ts` is the source and the mirror files are documentation; two of them
   would also double-apply their guarded `ALTER`s. Caught by reading `runner.ts`
   before writing the runner, and pinned by `the_mirror_files_are_not_the_source`.
4. **`rusqlite::Connection` is not `Sync`,** so the MCP server would not compile with a
   store inside `Fetcher`. Fixed with a mutex rather than a connection per call.
5. **Orchestration tests started hitting the cache** and asserting nothing, because a
   replayed answer has no engine telemetry. The default test config now disables the
   cache; the cache has its own tests.

## Measured after wiring

`parity live --repeat 3`, full run, both sides forced past their caches: **6 of 19
agree, 13 differ**. The previous run was 7 of 19, and the difference is inside the
reference's own variance — `g05` matched on only 1 of 3 runs this time. Nothing about
the shape of the disagreements changed: they are still the reference reporting `failed`
where this port returns results, plus the two array-query fixtures.

That is the expected outcome and it is worth stating plainly: **caching is not a
degradation-parity lever.** It removes a handicap the port had (it could not serve a
stored read at all), and it makes nine later behaviours observable, but it does not move
a number that is dominated by the reference being served decoys.

Two behaviours observed while wiring, both worth knowing:

- **Over MCP, two identical calls issued before the first returns both fetch.** The
  second does not wait for the first's write. Harmless — the reference does not even
  deduplicate concurrent calls — but a caller measuring "the cache works" must issue the
  second call after the first returns.
- **A cache hit reports `status: ok` even when the capture was `partial`.** That is
  D3a working as intended, and it means `parity live` would be measuring the cache
  rather than the engines if it did not pass `--force-refresh`.

## Risks

| risk | mitigation |
|---|---|
| the schema drifts from the reference's | the digests test in `ferret-core` already fails on any drift; the runner applies the files as data |
| `include_str!` paths break when a change is archived | learned the hard way in this project: the migrations live in `ferret-core`, not in `openspec/changes/`, so they are already on the stable side |
| a cache hit returns a bodiless row and reads worse than a fetch | the completeness level is stored with the row and a shell capture is treated as stale, as the reference does |
| the parity harness silently measures the cache instead of the engines | `--force-refresh` is passed to both binaries; the run header prints the flags |
