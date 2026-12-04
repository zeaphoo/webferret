## Context

See `proposal.md` — Why. `ferret-core` already owns the wire types and passes
shape parity over all 71 captures. What is missing is a process that produces
them: six crates, one binary, two tools.

Two constraints from the baseline shape this design:

1. **DuckDuckGo failed 36 of 36 attempts from this host.** DDG is the engine the
   reference leans on and it returns a captcha here. A port that treats a captcha
   as an unexpected error will look broken in exactly the environment it is
   developed in.
2. **Fast tier is the only honest slice.** Content enrichment needs a browser and
   a cache, both of which belong to later changes. Fast tier exercises engines,
   fusion, scoring, and the whole degradation vocabulary — without them.

## Goals / Non-Goals

**Goals**

- One code path per tool, projected three ways (CLI, MCP, stream), with the
  projection differences visible in one place each.
- Degradation parity measurable: the same query through both binaries, compared
  on the fields that can be compared fairly from a captcha'd IP.
- Every failure reaches the caller with a code, a stage and, when there is a fix,
  a hint.

**Non-Goals**

- Verticals beyond `general`. The intent router exists and reports `general`; the
  other five pools arrive with `m2`.
- Verbatim evidence excerpts (`read: N`), rerank, content enrichment.
- Caching of any kind. That is `m1`, and a cache would confound degradation parity.
- A ranking threshold. Reported, never asserted.

## Decisions

### D1. Six crates, one dependency direction

```
cli -> { mcp, search, fetch } -> http -> config -> core
```

`search` and `fetch` never import each other. `mcp` and `cli` never contain tool
logic: they translate a payload, by construction and by review. That is what
makes "one payload, three projections" checkable rather than aspirational.

*Alternative rejected:* a single `ferret` crate with modules. Cheaper to start,
but nothing then prevents a tool from formatting its own output, which is the
defect this project keeps citing in the reference.

### D2. Engines are data, dispatch is code

An adapter is a struct implementing one method, plus a registration entry carrying
its weight, quality tier and capabilities. The orchestrator owns budgets, resting,
and fusion; an adapter owns only "turn a query into results or an error".

*Alternative rejected:* a trait with lifecycle hooks per engine (probe, warm,
reset). Eight of the reference's twenty-two adapters need none of that, and the
hooks would become the place coupling hides.

### D3. Per-engine budgets are three deadlines, not one

Mirroring the reference because the behaviour is contract, not style:

- per-engine abort: 10 s
- pool soft deadline: 3.5 s — engines still in flight are recorded and abandoned,
  their requests keep running
- chronic budget: 1.2 s for engines the breaker has repeatedly tripped

The soft deadline is what keeps a straggler from dragging the response, and the
recorded abandonment is what makes `engine_telemetry` honest.

### D4. A captcha is a typed engine failure, never an exception

An adapter maps everything it sees onto a closed failure vocabulary
(`challenge`, `rate-limit`, `timeout`, `error`). A captcha is `challenge`. The
orchestrator turns that into a rest, a warning, and eventually `partial` or
`failed`. No path throws on a non-200.

This is the single most important design decision for this change: on this host
the *normal* case is engines failing, so failure must be the well-tested path.

### D5. The engine ledger is a file, not the cache database

The reference keeps engine health in SQLite. This change has no database, and
degradation parity needs the ledger to survive process boundaries just as much as
the reference's does. A small JSON file per engine under the data directory, written
atomically, is enough and keeps `m1`'s database out of this change's critical path.

Migration to the database, if ever wanted, is `m1`'s decision.

### D6. Fetch's ladder is an enum, not a chain of ifs

```rust
enum Tier { Http, Tls, Browser }
```

The router evaluates the cheapest applicable rung, observes the result, and
returns the next rung to try or a terminal outcome. In this change `Tls` and
`Browser` are declared but unimplemented, and requesting them yields
`tls_tier_unavailable` / `browser_unavailable`. Declaring them now means `m1`
adds behaviour, not vocabulary.

### D7. Extraction is one parse, three outputs

`linkedom`-equivalent in Rust is `scraper`, which parses once. Markdown, metadata
and links are projections of that one DOM. `dom_smoothie` supplies the
readability heuristic; `htmd` renders the markdown.

*Risk accepted:* the reference uses `defuddle` + `readability` and this uses
`dom_smoothie`. Extraction output will differ. `m1` owns closing that gap; this
change's fetch spec deliberately says "navigation is not the dominant content"
rather than naming a token-level similarity, because that number cannot be
honestly set before `m1` measures it.

### D8. Degradation parity compares fields, not URLs

Running both binaries at the same moment from the same IP means both face the same
captcha. What can be compared fairly: `status`, `reason`, the set of engine names
in telemetry, the set of warning codes, and whether the result count is in the same
band. What cannot: which URLs won.

So the harness asserts the former and *reports* the latter. A run where both
return `failed/all_engines_failed` is a pass — it is the same behaviour, correctly
observed by both.

### D9. Config is env-then-file, with `FERRET_` prefix

Same precedence the reference uses (`env > file > default`), different prefix, so
the two binaries can share a machine without fighting over `WIGOLO_*`. The one
exception is the data directory: it is read from `FERRET_DATA_DIR` and defaults to
`~/.ferret`, deliberately not sharing the reference's directory because the cache
semantics are not implemented yet and a shared directory would be a lie.

## Risks / Trade-offs

**DDG is unusable here, so the two-engine pool is effectively one.**
→ Mitigation: the orchestrator's skip/rest path is exercised by this on every run,
which is the opposite of a problem — it is the path that would otherwise be
under-tested. Degradation parity makes that observable rather than annoying.

**Two engines cannot demonstrate rank fusion meaningfully.**
→ Mitigation: fusion is unit-tested against synthetic lists where overlap is
controlled, and the integration test asserts only that a doubly-contributed URL
outranks a singly-contributed one at comparable ranks.

**`dom_smoothie` may be materially worse than `defuddle`.**
→ Mitigation: `m1` measures it against the captured fetch goldens. This change
does not claim extraction quality; its spec claims structure only.

**Adding six crates before a single tool works is a lot of surface.**
→ Mitigation: each crate lands with the test that justifies it, and the task order
puts a working `ferret search` at the halfway point rather than at the end.

## Migration Plan

Greenfield within the workspace; no migration. Rollback is `git revert`.

Order is forced by dependencies: `config` → `http` → `search`|`fetch` → `mcp`|`cli`
→ parity mode. The binary is runnable (`ferret search`) before MCP is wired, so
the slice can be verified without a client.

## Open Questions

- Whether `scraper`'s DOM plus `dom_smoothie`'s scoring can share one parse, or
  each needs its own. Answerable in implementation; it changes performance, not
  the approach, and not the specs.
- Whether the reference's exact soft-deadline constant is load-bearing for
  degradation parity. If the comparison shows it is, adopt 3.5 s verbatim; if not,
  keep it as a tuned value. No spec depends on the number.

---

## Adjustments made during apply (browser tier)

The browser rung was going to be `m1`. Measurement moved it into this change,
because the same measurement reframed it.

### A7. The ladder's first useful rung is the browser, not TLS

Planned order was HTTP → TLS → browser with TLS as the centrepiece. Measured
against Bing from a datacenter IP:

| client | user agent | result |
|---|---|---|
| curl, Chrome UA, warmed cookies | `Chrome/142` | unrelated pages (eMPF, Copilot, YouTube) |
| Chrome for Testing, `--headless=new` | `HeadlessChrome/151` | **on-topic results** |
| Chrome for Testing + UA override | `Chrome/151` | on-topic results |

The deciding variable was running a real browser engine, not the user agent string
and not, on this evidence, the TLS fingerprint. So the TLS rung stays declared but
unimplemented, and the browser rung is implemented. This is the opposite of the
original sequencing and the evidence is recorded above so it can be re-litigated
with data if a different site behaves differently.

### A8. No system-browser probe, matching the reference

An earlier draft of this design resolved a system-installed Chrome before the
managed build. Removed. The reference does not probe either, and the failure mode
was reproduced first-hand: Playwright pinned revision 1223 while the host carried
1234, which made the tier silently unavailable and turned the next request into a
175 MB auto-install that hung past 120 s.

Resolution is now: `FERRET_BROWSER_PATH` (explicit, never probed) → managed build →
`browser_unavailable` with an install hint.

### A9. Chrome for Testing, not Playwright's CDN

The two ship the same thing — a Playwright-installed chromium reports itself as
"Google Chrome for Testing 151.0.7922.34". The official endpoint wins because it
removes a Node/Playwright dependency, publishes every platform, and is versioned by
a JSON index rather than by a JS package's internal revision table.

### A10. Waiting for content is polling, not sleeping

A fixed settle of 1.2 s produced 3 222 characters of navigation chrome from a real
SERP. Six seconds produced the results. Rather than pick a constant, the session
polls `document.body.innerText.length` and stops after two equal samples, with an
8 s ceiling. Measured result on the same page: 6 705 characters — more than the 6 s
sleep, and a static page costs a few hundred milliseconds instead.

### A11. Scope note, recorded honestly

This change's spec originally said "the HTTP rung only". The browser rung is
therefore a **spec delta on this change**, not a silent addition. Requirements for
managed installation, no system probing, atomic install, content-stability waiting
and identity reporting were added to `specs/fetch/tiers/spec.md` before the code was
written, and `openspec validate` passes with them.

### A12. Two defects the new tests caught

- **Zip-slip guard was wrong.** `Path::starts_with` is component-wise and does not
  resolve `..`, so `out/../../escape` passed a naive prefix check while pointing
  outside the destination. The guard now rejects any `..` component in the entry
  name. Found by `a_zip_slip_entry_is_rejected`, which failed on the first run.
- **The close path raced.** `Browser::close` sends a CDP command and waits for the
  handler to observe the reply; aborting the driver first left it unanswered, so
  Chromium was killed in the background and the caller saw a "not closed manually"
  warning. Fixed by closing, waiting for the child, then aborting.

### A13. A7 was half wrong: the search lane needs the TLS rung

The first live degradation parity run (`live-parity-analysis.md`) measured 7/19
agreement, and eight of the twelve disagreements share one shape: the reference
returns results and this port's off-query guard empties the set.

A7 concluded from the fetch experiments that "a real browser engine, not the user
agent and not the TLS fingerprint" was the deciding variable. That was measured on
**fetch**. The search lane has no browser in either implementation — the reference
unsticks Bing with `EngineSession`: a pinned browser TLS profile, a matching OS
profile, and a warm-up visit before the first query. This port issues a bare
`reqwest` request.

So the conclusion splits, and both halves are measured:

| lane | what unsticks a soft-blocked origin |
|---|---|
| fetch | a real browser engine |
| search | TLS/HTTP2 fingerprint + session continuity + warm-up |

The engine lane therefore needs a TLS/session rung before more adapters are worth
adding — otherwise every new engine inherits the same soft block. That is the first
task of the next change, and `parity live` is how its success gets measured.

Three inversions are recorded too: g03/g08/u01 have this port producing results
where the reference produced none, because Wikipedia answered. On u01 (a nonsense
query) that is a defect, not a win — a nonsense query returning a result means the
prefix matcher is too willing.
