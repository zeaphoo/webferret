# Reading search results: evidence and citations

A `search` call dispatches engines and fuses their answers. Reading the result pages is a
**second, separate tier**: `ferret-search` has no dependency on `ferret-fetch`, so a dispatch-only
search cannot read a page even by accident (`crates/ferret-search/tests/dependency_graph.rs`). This
document specifies the tier that does read, and the evidence it returns.

## When pages are read

| input | reads | how many |
|---|---|---|
| `search_depth: ultra-fast` | never | — |
| `search_depth: fast` | never | — |
| `search_depth: balanced` (default) | only when `read` or `include_full_markdown` is set | `read` or `max_fetches` |
| `search_depth: deep` | yes | `max_fetches`, else 3 |
| `read: N` | yes, the top N results exactly | `N` (0..=3) |
| `read: 0` | no | — |
| `include_full_markdown: true` | yes | `max_fetches`, else 3 |

Rules that decide the plan:

- An explicit `read` wins over the tier. `0` turns reading off.
- `max_fetches` caps an implied read (deep tier, `include_full_markdown`) and is itself capped at 20.
- A `read` the tier cannot honour (for example `fast` with `read: 2`) is **not** silently ignored:
  the response carries a `notice` naming the tier.
- `read` outside 0..=3 is refused with the sentence
  `read must be a whole number from 0 to 3; got N`.
- Pages are read in result order, concurrently, with the ordinary fetch ladder and cache. No engine
  is re-queried, and no result is dropped because its page failed.

## What a failed page means

A failed read marks the result and stops there.

| fetch outcome | `fetch_failed` | body |
|---|---|---|
| stage / single / total timeout | `stage_timeout`, `timeout`, `total_timeout` | the result's own snippet, with `content_from_snippet: true` |
| anti-bot challenge | `blocked_by_challenge` | empty |
| HTTP error status | `http_status` | empty |
| anything else (transport, missing browser) | `error` | empty |

Three consequences, each deliberate:

- **A failed page is never replaced by a lower-ranked result.** With `read: N` the caller asked for
  the top N; a substitute would hide which sources were consulted.
- **A snippet is only promoted for a timeout.** A slow page still has usable snippet text; a 403 or
  a challenge does not, and the failure stays recorded either way.
- **A missing browser is a machine failure, not a page failure.** It is reported as `error` and
  never cached; installing the browser makes the same page readable.

The three non-timeout values are source-derived: the reference reports this field as free text,
so the classes above are a closed set in this build because a caller branches on them.

## Passages

A page's markdown is cut on blank-line runs. Each block is trimmed and kept when it is:

- at least 40 characters, and at most 500 (clipped at a character boundary);
- not a heading, table row, fence, or a list item of 120 characters or less.

Every surviving block records the **character** offset of its trimmed start and of its excerpt end
in the source markdown, plus the nearest preceding heading. The reference does the same; offsets are
characters rather than bytes so a CJK page cites correctly.

## Which block becomes evidence

The block with the most distinct query-token hits wins; if none contains a query token, the first
substantive block does. Query tokens are lowercased runs of at least two characters — a tie-breaker,
not a relevance model.

This is a **recorded divergence**: the reference's keyless fallback takes each page's first
paragraph unconditionally, because its real path is a cross-encoder reranker this build does not
ship. Choosing a block that mentions the query is deterministic, local, and strictly better than
the same page's introduction when the introduction is a table of contents.

One evidence item per read page, at most 20 per response.

## Scoring and ordering

`evidence[].score` is the **result's** relevance score, not a passage score: with no reranker there
is no second opinion to report, and inventing one would imply a model. Items are sorted by that
score, ties keeping the higher-ranked result's passage.

An excerpt that is mostly markdown link markup (`](` or `http`) is dropped: it is navigation, not
evidence.

## Citations

When at least one evidence item survives, `citations[]` carries one entry per returned result:

| field | value |
|---|---|
| `index` | 1-based position in `results[]` |
| `title` / `url` / `snippet` | copied from the result |
| `citation_id` | the `citation_id` of that URL's highest-scoring evidence item, absent when the page was not read or produced no evidence |

`citation_id` is the first 12 hex characters of `sha256("<url>#<start>")`. The reference uses
SHA-1 over the same input; the identifier is opaque to callers, and using the hash already in the
tree avoids a second digest dependency. This is a recorded divergence.

`evidence[]` and `citations[]` are absent (not empty) when nothing was read or nothing survived.

## Budgets

`max_tokens_out` is the budget for **page text**, the same way `cache`'s budget covers bodies
rather than keys. The JSON envelope is not counted.

- Evidence excerpts are spent from the front, in score order; an excerpt that does not fit is
  truncated; items past the budget are dropped. With no `max_tokens_out`, the evidence budget is
  4000 tokens.
- `include_full_markdown` attaches `results[].markdown_content` and spends the same
  `max_tokens_out` across the bodies in result order, emptying the ones past it. The result stays,
  with its URL and title, so a caller can ask for that page specifically.
- `fetch_time_ms` is the wall time of the reading pass and is added to `total_time_ms` /
  `response_time_ms`. A dispatch-only search reports `fetch_time_ms: 0`.

## Not covered

- **A reranker.** No cross-encoder, no remote scoring, no model download.
- **An LLM answer.** `format: answer`/`stream_answer` do not synthesize text; `stream_answer`
  projects the existing payload.
- **Interaction.** No click/type/scroll/screenshot and no authenticated sessions: reading a page is
  `fetch` without interaction.
- **A crawl.** Reading is bounded by the result list and 20 pages; walking a site is `crawl`.

## How to check

- `cargo test -p ferret-fetch --lib page_read` — plan, passages, offsets, ranking, budget, failure
  mapping, citation stability.
- `cargo test -p ferret-mcp --test search_params` — refusals and the fast/ultra-fast tier promises.
- `cargo test -p ferret-search` — filters, cache bypass, and the fast tier's `fetch_time_ms: 0`.
