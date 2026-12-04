# Storage, so nine behaviours become observable

## Why

Every tool still to be built reads or writes the cache, and none of them can be
compared against the reference until a cache directory exists. Nine of the ten MCP
tools depend on it: `extract` and `cache` read it, `diff` and `watch` need it to
compare against, `crawl` needs it to resume, `research` and `agent` accumulate into it.

The schema has been sitting in `crates/ferret-core/migrations/` since
`establish-contracts`, copied verbatim and digest-checked, with nothing able to use it.
This change makes it live.

It is also the only remaining piece of the reference's fast path that is missing. Two
concrete behaviours are unreachable without storage:

- `fetch` cannot serve a settled read, so a repeated fetch pays the network every time
  and `fetch_method: "cache"` — a value in the closed set the contract already
  declares — can never appear.
- `search` cannot answer a repeated query, so `cached`/`cached_at` on a result item
  are always absent.

## What changes

- **New crate `ferret-store`.** Opens `$FERRET_DATA_DIR/cache.db`, applies the ten
  migrations in order, and exposes the two tables the fast path uses: `url_cache` for
  page reads and `search_cache` for answer sets.
- **The cache rung becomes real.** `fetch` consults the cache before the HTTP tier and
  writes to it on success; `search` consults `search_cache` before dispatching engines.
  A machine failure is never cached as a settled read.
- **`--force-refresh` on both one-shot commands**, because a cache that cannot be
  bypassed cannot be measured: the parity harness has to force the reference past its
  cache and must be able to force this port the same way.
- **`ferret cache`** for inspection and maintenance — `stats`, `ls`, `get`, `query`,
  `rm` — because a cache you cannot look inside is a cache you cannot debug.

## What is explicitly NOT covered

- **The `cache` MCP tool.** The reference's version does hybrid FTS-plus-vector search
  and change detection with re-fetch; both depend on pieces that do not exist yet
  (embeddings, `m5`'s change detector and diff engine). Shipping a `cache` tool that
  answers differently from the reference's would be worse than not shipping it.
- **Vector search.** `sqlite-vec` is a loadable extension, not a bundled one; the
  reference soft-fails it on platforms where it will not load. Migration `001` declares
  `requiresVec`, so it is skipped and the absence is reported rather than faked.
- **`domain_routing`, `domain_boilerplate`, `crawl_etags`, `watch_jobs`, feed items and
  clearance tables.** Created because they are in the migrations, unused until the
  changes that own them.
- **Expiry sweeps and a background writer.** A row is judged at read time, exactly as
  the reference does it; nothing expires rows eagerly.

## Parity layer this change is accountable for

**Shape parity**, and it is the first change since `establish-contracts` where that is
the primary claim rather than a non-regression. Caching changes the wire: `cached`,
`cached_at`, `fetch_method: "cache"`, `stale`. Every one of those is already in
`contracts/fields.md` with a presence rate below 100%, so the obligation is to produce
them under the same conditions and not otherwise — which is testable offline against
the goldens, and testable live by fetching the same URL twice.

Degradation parity is expected to move only by removing the port's "cannot cache"
handicap; it is not the target of this change.
