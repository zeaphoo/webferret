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

---

## D-2. A missing browser tier fails fast

**Reference:** when the browser tier is needed but no engine is installed, the
reference **installs one inside the request**. Observed in
`parity/golden/search/d03.json`:

```
[wigolo warmup] Installing browser engine (chromium)...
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
