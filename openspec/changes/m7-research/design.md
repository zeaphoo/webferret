# Design

## D1 — the report is the brief, and the response says so

The reference's `ResearchOutput.report` can come from three places. Here it always comes from the
third: `renderBriefReport` weaving the structured brief into a document with a heuristic summary,
per-claim citations, an agreement section and open questions. `sampling_supported` is `false`, and
the report's own title says "Research Brief" rather than "answer".

That is not a degradation to apologise for. It is what the reference produces for every MCP client
that does not implement sampling, which is most of them — and it is *auditable* in a way an essay
is not: every sentence in it is either quoted from a source or a count of them.

## D2 — research does not use search's ranking, and that is the point

`search` fuses by reciprocal rank and normalises. Research merges on URL, keeps each page's best
score, and counts how many engines independently returned it — then boosts for consensus (+0.05,
+0.10, capped +0.12), for the canonical domain of a subject the question names, for the docs hosts
it names, and for authoritative TLDs.

Two different questions: "in what order did the engines put these" versus "do the engines
independently vouch for this". The reference asks the second one here, so this port does too.

**One consequence, stated rather than hidden:** the score is `1/(60+rank)` — this project's own
fusion constant — because this port's adapters do not compute a score and the reference's each
compute their own. So the absolute numbers differ, and the `score < 0` floor cannot fire. The
reference's keyless path has the same property (it passes non-negative engine scores through), so
the behaviour is the reference's; only the arithmetic differs.

## D3 — the gates run before the slice, not after

A candidate rejected for being a homepage frees its slot for the next-ranked candidate. Running the
gate after `take(max_sources)` would have meant nine sources instead of ten for no reason. Same for
the content gate's over-fetch buffer: 0.6 × `max_sources` extra candidates are fetched so that a
shell capture does not leave a hole.

**The content gate fails open.** When every fetched page is gated away, the answer is those pages
rather than nothing: mediocre sources beat no sources, and the ranking already ordered them. This
is reproduced deliberately, with a test.

## D4 — boilerplate is the enemy of a brief

A brief is evidence, and a fabricated finding is worse than a missing one. So the paragraph that
becomes a key finding is screened: a photo credit (`(AP Photo/…)`), an author strip (`By Jane
Smith | 5 min read | …`), a run of share/follow labels, and a navigation chain (`Home | News |
Tech | About`) all look like sentences to a length heuristic and none of them are.

Two details carry the discrimination. A sentence that opens with "By" is prose and ends with a
period; a byline strip has no terminal punctuation and carries chrome. And a navigation chain is
short labels joined by separators — the *shape*, not a keyword list, is what identifies it.

## D5 — citations must resolve or be absent

Every `[n]` in the report indexes the `sources` array from one. A finding whose source index is
missing or out of range gets **no** citation rather than a plausible one, and source-derived text
is neutralised before interpolation: a page could otherwise inject a `### Verdict` heading or a
forged `[9]`.

Highlights are the one place this port reproduces a defect: they index the *fetched* view, not the
full sources array, so a leading unfetched row shifts them by one. That is the reference's
behaviour; it is asserted in a test so that "fixing" it is a visible decision.

## D6 — the cache was failing silently under a held lock (fixed)

Not part of research, found while running the suite: cache tests failed about one run in seven.
The cause was `SQLITE_BUSY`: better-sqlite3 opens every database with a 5000 ms busy timeout, and
rusqlite's default is 0. A read that met a write lock failed instantly; `get_search` returned an
error; `search` logged at debug and dispatched. So a second process at the same moment got a
re-search instead of a stored answer — in production, not just in tests.

`PRAGMA busy_timeout = 5000` now matches the reference's effective behaviour, with a test that
reads the pragma back.

## D7 — the contract refused to be derived from half a capture set (fixed)

The first pass of this change ran `derive-contract.mjs` after capturing two of eight research
fixtures. The inventory described `brief.sections.comparison` as absent and
`sources[].content_completeness` as missing, and the generated Rust types were **narrower than the
wire** — the kind of defect that shows up as a `key-lost` failure only if a capture happens to
exercise it.

`derive-contract.mjs` now refuses to run when a fixture file lists an id with no golden file, and
says which. A capture directory holding fewer results than its fixture list is a half-finished
run, not an input.

## Risks

| risk | mitigation |
|---|---|
| a research call fetches up to 30 pages | per-query and total budgets per depth, a 15 s per-page ceiling, and `max_sources` |
| the deterministic brief is mistaken for an answer | the report's title says "Research Brief", the summary says "heuristic", and the wire says `sampling_supported: false` |
| the report's findings are junk when the engines return decoys | `rejected_sources` reports what was dropped and why; the gates that would catch it are the reference's |
| a shared cache db under two processes | the busy timeout now waits instead of failing |
