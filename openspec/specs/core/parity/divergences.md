# Divergences from the reference

Behavior the port intentionally does **not** reproduce. Each entry is an
exemption the shape-parity check reports as `known divergence: <reason>` rather
than a failure. See the `core/parity` spec — "Divergence from the reference is recorded
explicitly". This file is the standing register; it outlives the change that
created it, so `crates/ferret-core` includes it from here.

Adding an entry here requires evidence, not opinion: name what was observed, and
what the port does instead.

---

## D-1. Page bodies are cached on `search`

**Reference:** never cached. Every body fetched during search enrichment is
discarded, and the reference logs a warning per page:

```
{"level":"warn","msg":"cacheContent failed","module":"cache",
 "data":{"error":"Database not initialized. Call initDatabase() first."}}
```

**Observed in:** `parity/golden/search/c03.json`, `d03.json` and the other
full-tier captures. The warning fires after the embedding service has already
shut down, so the content-fetch stage is still running when the one-shot CLI
path closes the database.

**Port:** caches the body normally.

**Why:** the reference behavior is a shutdown race in one entrypoint, not a
design decision. A user running `ferret search` twice should not pay for the
same pages twice. Reproducing it would mean reproducing a bug.

**Risk of diverging:** a differential test that compares cache row counts between
the two implementations will disagree after a `search`. Expected; the check
exempts `url_cache` writes on the `search` path.

**Consequence now that storage exists (`m2-storage-cache`):** the same race means
the reference's one-shot CLI never *reads* its search cache either, so
`webferret search` always dispatches while `ferret search` serves a stored answer on
the second identical query. Wall time differs by an order of magnitude and result
items carry `cached_at` on the port's side only. Anything comparing the two must
pass `--force-refresh` to both; the parity harness does, and its report header
says so. The alternative — reproducing the bug so the two CLIs behave alike —
was rejected: the reference's *MCP* path caches, and that is the path people use.

---

## D-2. A missing browser tier fails fast

**Reference:** when the browser tier is needed but no engine is installed, the
reference **installs one inside the request**. Observed in
`parity/golden/search/d03.json`:

```
[webferret warmup] Installing browser engine (chromium)...
```

The call then exceeded a 120 s budget and had to be re-captured with a 240 s
timeout.

**Port:** returns `browser_unavailable` immediately, with a hint naming the
command that installs the engine.

**Why:** a 175 MB download inside a tool call is unbounded latency for an
operation that promised a timeout. It is also the reason a host with a *newer*
browser installed (revision 1234 vs the pinned 1223) silently loses the tier
entirely — the auto-install path hides the mismatch instead of reporting it.

**Risk of diverging:** a first-time user who expects the reference's
self-healing setup will instead get an actionable error. Acceptable; the error
names the fix.

---

**Observed a second time, on another surface:** capturing `watch` caused the reference to
download an 86 MB ONNX reranker into its data directory on the first `watch list`. Nothing in
that call asks for reranking. The capture directories are gitignored precisely because of this —
one `--tool all` run leaves ~104 MB of downloaded weights behind.

## D-3. The payload has one typed source of truth for its three projections

**Reference:** the `warning` → `notice` rename is implemented at the MCP content
builder (`src/server/search-response.ts`), independently of the CLI formatter
(`src/repl/formatters.ts`) which prints `warning` as-is. Two places encode the
difference, and `format=stream_answer` adds a third reshape.

**Port:** one typed payload plus three explicit projection functions in the
surface adapters. Same observable output.

**Why:** not a behavior change — a defect-class removal. Two independent
implementations of the same rename will eventually disagree.

**Risk of diverging:** none observable; the check compares output, and the output
matches. Recorded because "the code is structured differently" should be stated,
not discovered.

---

## D-4. An empty answer is not stored

**Reference:** writes the answer set to `search_cache` even when it holds no
results, so a query that was blocked or degraded is answered from storage for the
whole TTL (a day by default) without asking the engines again.

**Port:** stores only answers that contain at least one result.

**Why:** an empty answer is indistinguishable from "every engine was blocked right
now", which is the single most common outcome from a datacenter egress — 41% of the
baseline capture. Caching it turns a transient condition into a day-long one, and
the failure is invisible: the second caller sees a normal-looking empty result set
that no engine was asked about.

**Risk of diverging:** a caller who repeats a genuinely empty query pays for the
search again. That is the cheaper mistake, and it is in the direction that
self-corrects as soon as the engines recover.

---

## D-5. `cache --check-changes` can actually re-fetch

**Reference:** `handleCache` re-fetches each matching page through a `SmartRouter` and
compares. The MCP server passes one; the CLI (`repl/commands/cache.ts`) calls
`handleCache(input)` with no second argument, so every entry comes back
`changed: false, error: "no router available for re-fetch"`. Captured as `c06`, byte for
byte — a flag that cannot do the thing it is named for.

**Port:** the CLI passes the fetcher it already holds, so `ferret cache
--check-changes` answers the question it was asked.

**Why:** the MCP path is the contract; the CLI path is a wiring omission. Reproducing
an omission would make this port's CLI worse for no gain in compatibility — nothing
consumes the CLI's JSON but a human.

**Risk of diverging:** the captured `c06` shows an `error` per entry and no
`diff_summary`; this port shows a verdict. Both validate against the same generated
type, because `ChangeReport` declares `error`, `previous_hash` and `diff_summary`
optional. A caller who compares the two CLIs byte for byte sees a difference; the
`fields.md` presence rules and the shape check both still hold.

**A note found while testing this:** comparing a re-fetch against rows captured by the
*other* implementation reports every page as changed, because the body being compared
is that implementation's extractor output. That is expected and is why change
detection is measured within one implementation, not across two.

---

## D-6. The database file is `cache.db`, not `cache.db`

**Reference:** `<data dir>/cache.db`.

**Port:** `<data dir>/cache.db`.

**Why:** the reference's name is its own tool's name, and this port's data directory
(`~/.ferret`) is not that tool's. Naming a file after a different program inside our own
directory would be the confusing choice.

**Consequence, stated because it was tested:** the *schema* is interchangeable — a
`watch_jobs` row written by one implementation is read, listed, updated and hashed
identically by the other, ids included — but the two do not find each other's file without
one `cp`. Every cross-implementation comparison in this project does that copy, and says so.
"Interchangeable directory" therefore means *schema and content*, not *same path*.

---

## D-7. Extracted prose is not comparable, and the arrays are capped

**Reference:** readability + its own markdown converter, no cap on `links` or `images`.

**Port:** `dom_smoothie` + `htmd`, `links` capped at 200 and `images` at 100.

**Why:** the readability stack is a dependency choice, not a behaviour to reproduce; two different
extractors produce different markdown from the same page, and forcing them to agree would mean
copying the reference's text. The caps are this port's own decision: a documentation index with 475
links buries the body the caller asked for, and every consumer of the list is a crawler that is going
to apply a budget anyway.

**Consequence, stated because it is what the parity check does:** `linkedom`-shaped output is never
compared by value across implementations. `images[]` is exempted in the shape check for this reason,
and the markdown body is compared only for non-emptiness. Link and image *order* is still asserted
against captures, because order is behaviour: a crawler that visits a sorted list visits a different
site.
