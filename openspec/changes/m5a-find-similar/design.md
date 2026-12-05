# Design

## D1 — two legs of three, reported as two

The reference reports `embedding_available: false` and a `cold_start` notice when its index is
empty. That is not a degraded mode it hides — it is a field, which is why this port can ship a
hybrid retriever without an embedding model and still tell the truth.

`method` names the strongest leg that answered: `fts5` for cache only, `search` for web only,
`hybrid` for both. Never `embedding`, because there is no embedding leg to name.

## D2 — the score is the raw fused signal, not a normalised one

Search's RRF normalises by the maximum so the top result is `1.0`. This tool does **not**: a
first-ranked cache hit scores `1/61 ≈ 0.0164`. That looks like a bug and is the point — a
"find similar" caller is asking *how strong* the match is, and normalising away the absolute
signal is how a weak match comes to look like a strong one.

The reference says so in its own advisory ("per-result relevance_score replaced with raw
fused_score so callers see actual signal strength"), and the captures show `0.0164`, `0.0161`,
`0.0159` in descending rank order.

## D3 — a page is not similar to itself

A URL seed is excluded from the results. It contributes its key terms — title first, then
headings, bold, and the opening paragraph — and then steps out of the way. Without that exclusion
the seed page is always its own best match: true, and useless.

## D4 — what the advisory says, and why it names a knob

`cold_start` is a single string that concatenates its causes. Two are detectable here: no
embedding index (always, in this build), and fewer than three cache matches — with the cache's
size named, so a caller can tell "my query is odd" from "my cache is empty". A weak top result
adds the raw-score explanation, which is where it belongs.

The reference's third case, "the cache is thin overall", needs statistics taken mid-flight and is
not emitted. The text names the environment variable the reference would tune rather than
inventing a knob this port does not have, because an advisory that does not say what to change is
noise.

## D5 — the comparison is structural, and that is not a cop-out

The captures were made against the reference's own baseline cache: 51 pages accumulated by the
earlier captures. This port's cache holds whatever *it* has fetched. Comparing result sets would
compare two corpora and call the difference a defect.

So what is compared is what does not depend on the corpus: the payload shape (96 captures through
the same check as every other tool), the leg bookkeeping, the score arithmetic, and the
advisory's structure. All of those are unit-tested; the result list is exercised live and its
shape recorded.

## D6 — the generator learned that a path can mean two things

`results[]` is a scored web page in `search` and a cached document with match signals in
`find-similar`. The generator's struct-name table was keyed by path alone, so the second tool
emitted `SearchResultItem` inside its own module. There is now a tool-scoped table consulted
first, and a tool name with a hyphen in it (`find-similar`) is written as `find_similar.rs`.

## Risks

| risk | mitigation |
|---|---|
| FTS5 OR-matching returns unrelated pages for a nonsense concept | the capture shows the reference does exactly this (f06 matches a Rust ownership page for `zzzz no such concept qqqq`); the advisory and the raw score are what tell a caller |
| the web leg makes the tool as slow and as flaky as search | `include_web` is the caller's switch, and the cache leg answers in milliseconds |
| `cold_start` drifts from the reference's wording | the structure is tested and the first cause's sentence is the reference's; exact wording is not asserted |
