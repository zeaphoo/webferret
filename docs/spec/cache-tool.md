# The `cache` tool

The store as a surface rather than as a detail of fetch. Four verbs share one entry point because the
tool schema is one tool with flags, and a response carries **exactly one** of `results`, `stats`,
`cleared` or `changes` — or an `error`.

## Precedence

A caller who asks for two verbs at once gets one answer, chosen in this order:

1. `check_changes`
2. `stats`
3. `clear`
4. the default read

The order is the algorithm, so it is one function rather than a sequence of early returns a reader has
to trace.

## The four verbs

| verb | does | answers with |
|---|---|---|
| read | a filtered full-text/URL/date query over the store | `results` |
| `stats` | rows, characters, oldest and newest timestamps | `stats` |
| `clear` | deletes everything the filter matches | `cleared`, the row count |
| `check_changes` | re-fetches every matching page and compares | `changes` |

Limits: a read takes the caller's limit or 5 — a cache can hold thousands of rows and a response is a
token budget, not a dump. A change check takes the caller's limit or 100, because it wants everything
that matches rather than a page of it.

A `max_tokens_out` budget applies to the read's markdown, spent from the front across the aggregate
rather than per item.

## Failure and refusal

- **No store** — the cache is disabled — is an `error` naming the switch to enable. An empty result
  list would read as an empty cache, which is a different fact.
- **`clear` with no filter** is refused by name: `clear requires at least one filter (query,
  url_pattern, or since)`. "Delete everything" is a different request with its own name, so this one
  refuses rather than assuming.
- A store error is reported as **the database's own sentence**, without this crate's prefix: a caller
  who quoted `AND OR` sees the same `fts5: syntax error near …` from both implementations.

## `check_changes`

Each matching row is re-fetched and compared, and each entry fails on its own: one unreachable page
does not silence the report on the rest.

Three orderings matter:

- **The old values are read before the re-fetch.** A re-fetch writes, so reading the row afterwards
  compares the page with itself.
- **`current_hash` is the hash the store *held*.** It is the previous body's hash, not the one just
  fetched, and it is reported even when the entry's re-fetch failed — which is why the field's name is
  worth a second look and the type says so.
- **A failed re-fetch is `changed: false` with an `error`.** False here means "no comparison happened",
  not "the page is the same", and the error is the only thing that distinguishes them.

The re-fetch passes `force_refresh`, because a cached answer would compare the page with itself just
as surely as reading the row afterwards would.

## `mode=hybrid`

Runs when an embedding service is configured **and** the local vector table has vectors for it (see
`embeddings.md`). The full-text and vector legs are fused by reciprocal rank, `k = 60`; the caller gets
the fused order with bodies, including vector hits the text leg missed.

The filter's **query** is not applied to the vector leg: the query is what the vectors are compared
against, so applying it as a full-text restriction would turn semantic retrieval back into keyword
retrieval. `url_pattern` and `since` do apply — they say which pages the caller is willing to see.

When the service is absent, the table is empty, or the embed call fails, the request falls through to
full-text. The fall-through is **logged to stderr**, so it is not a silent substitution: stdout
carries the protocol.

## Acceptance

| pin | means |
|---|---|
| `c01` stats: 51 rows, `10.623989` MB, both timestamps | the stats verb and its rounding |
| `c02`–`c04` results, with `limit` respected | the read verb |
| `c05` clear with no filter → `clear requires at least one filter (query, url_pattern, or since)` | the refusal, word for word |
| `c06` changes with `error: "no router available for re-fetch"` | the failure path; this port answers it instead (divergence `D-5`), which is why the capture is not reproduced |
| `c07` a `max_tokens_out` budget applied to markdown | the budget |
| `c09`, `c11` empty result sets are `results: []`, not an error | no matches is an answer |
| `c10` a `since` bound | the date narrow |
| a response carries exactly one verb's field | the precedence |
| a vector-only hit comes back with its body | the hybrid leg |
| a page on both legs outranks one on either | the fusion |
| `url_pattern` narrows the vector leg too | the filter split |
