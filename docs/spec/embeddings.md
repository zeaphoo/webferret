# Embeddings: the opt-in semantic layer

Three features can rest on embeddings — the vector leg of `find-similar`, `cache mode=hybrid`, and
the `context_cosine` component of `search`. All three are **off unless an OpenAI-compatible service
is configured**, and all three degrade to their keyword form when it is not. There is no bundled
model and no `sqlite-vec` extension: the local table is a plain SQLite table of `f32` blobs compared
by a brute-force cosine scan in Rust.

That is a product decision, not a shortcut. A loadable native extension is a `.so`/`.dylib` per
platform, and an ONNX runtime is a second binary's worth of dependency; the keyless install must
remain one binary that works offline. A service the caller already runs is a different bargain, and
the caller opts into it.

## Configuration

| variable | meaning |
|---|---|
| `FERRET_EMBED_API_BASE` | base URL of an OpenAI-compatible service; unset (or empty) disables embeddings |
| `FERRET_EMBED_API_KEY` | optional bearer token |
| `FERRET_EMBED_MODEL` | model name sent with each request (default `text-embedding-3-small`) |
| `FERRET_EMBED_DIMENSIONS` | the width every stored vector must have (default 1536) |
| `FERRET_CONTEXT_RANK` | re-score search results by semantic closeness; off by default |

`embed_dimensions` is fixed per install because a table cannot mix widths and a query vector of the
wrong width is a configuration error, not a short comparison. Pointing at a different model means
changing the width to match it; vectors stored under the old width are ignored.

Validation at startup: an `http(s)` base, a width between 1 and 8192, a non-empty model name.

## The request and the answer

`POST <base>/embeddings`:

```json
{ "model": "text-embedding-3-small", "input": ["title\nbody", "…"] }
```

At most 32 inputs per request; a larger batch is split, in order. An input longer than 8,000
characters is cut on a character boundary before it is sent: many servers reject an over-length body
rather than truncating it, and a long page must not fail a cache write that has nothing wrong with
it.

The answer must be `{"data":[{"index":0,"embedding":[…]}, …]}`. An omitted `index` is read in array
order — for a full batch that is the same contract, and some servers omit it. Every rule below is an
**error**:

- `data` is missing or not an array;
- the count differs from the inputs;
- an index is not an integer, is negative, out of range, or duplicated;
- a vector is not an array, has the wrong width, or holds a non-finite value;
- the status is not 2xx, the body is not JSON, or the request times out.

A failed batch is not partially applied. The client returns an error and the caller decides what a
missing vector means; in every caller here it means "this page keeps no vector" and the keyword path
still answers.

The API key is sent only as a bearer header. The client's `Debug` prints `<redacted>`, and no error
string carries the header.

## The local table

```sql
CREATE TABLE ferret_page_vectors (
  url          TEXT PRIMARY KEY,
  model        TEXT NOT NULL,   -- provenance id: model @ endpoint
  dims         INTEGER NOT NULL,
  content_hash TEXT NOT NULL,   -- the page body the vector was computed from
  vector       BLOB NOT NULL,   -- f32 little-endian components
  updated_at   TEXT NOT NULL
);
```

- **One current vector per URL.** Re-embedding replaces the row.
- **`model` is a provenance id**, not the request's model name: `model @ endpoint`. Two services can
  serve the same name with different weights, and a vector from one is not comparable with a vector
  from the other. Filtering by this id keeps the spaces apart.
- **`content_hash` is the page's hash at embedding time.** A page that changed afterwards has a stale
  vector; queries do not use it, and the next backfill replaces it.
- A row whose blob length disagrees with its recorded width is **skipped**, never compared: a cosine
  over a truncated vector is a number about nothing.

The table is created outside `ferret-core/migrations/`, because that directory is digest-checked
against the reference and this table has no counterpart there. It is additive: a directory written
by the reference opens here and gains one empty table.

## Backfill: `ferret embed`

```
ferret embed [--limit N] [--force]
```

Walks the newest cached pages that have no current vector for the configured provenance id, embeds
each, and writes the result. `--force` re-embeds pages whose vector is still current. One page's
failure does not stop the run; the report says how many failed.

Output:

```json
{ "model": "text-embedding-3-small @ http://127.0.0.1:8081/v1/embeddings",
  "dimensions": 1536, "embedded": 40, "failed": 0, "total_vectors": 40 }
```

Exit code is `0` when nothing failed and `1` when a page failed — a partial backfill is a tool
failure that a script can retry, not a success with a footnote. With no endpoint configured the
command exits `2` and names the variable to set: there is nothing to embed *into*.

`ferret embed` is CLI-only. The MCP surface stays at eight tools; a caller that wants vectors runs
the backfill, which is a maintenance action rather than a tool call.

## `find-similar`: the third leg

When a service is configured and the table holds vectors for it:

1. The query text is the concept, or — for a URL seed — the seed's title plus the opening of its body
   (bounded at 2,000 characters).
2. The query is embedded and compared with every stored vector by cosine. Only **positive**
   similarity is kept: a negative cosine is not a similar page.
3. The best `limit × 2` candidates join the fused list, ranked by cosine, with `source: "vector"`.

The seed is excluded, as from every leg. `include_cache=false` excludes the vector leg too: the
table is part of the local store, and a caller asking for the web did not ask for this machine's
pages by another route.

`embedding_available` is `true` only when a service is configured **and** the table has vectors for
it. With a service but an empty table, `cold_start` names the fix (`ferret embed`); with no service,
it says embeddings are unavailable. Both cases still answer from the remaining legs.

`method` names the legs that answered: two or more is `hybrid`, one is its own name (`fts5`,
`search`, `vector`), and none is `fts5` — the leg a keyword install always has.

## `cache mode=hybrid`

The full-text leg and the vector leg are fused by reciprocal rank, `k = 60`, and the caller gets the
fused order with bodies. The filter's **query** is not applied to the vector leg: the query is what
the vectors are compared against, so applying it as a full-text restriction would turn semantic
retrieval back into keyword retrieval. `url_pattern` and `since` do apply — they say which pages the
caller is willing to see.

A vector hit the text leg missed is read out of the store for its body; a result without markdown is
not a cache read.

If the service is absent, the table is empty, or the embed call fails, the request falls through to
full-text with a warning on stderr. stdout carries the protocol, so the fall-through is never a
silent substitution.

## `context_cosine` in `search`

With `FERRET_CONTEXT_RANK=1`, the fused list is re-scored by semantic closeness to the query:

```
cos        = cosine(embed(query), embed(title + "\n" + snippet))
multiplier = 0.8 + 0.4 × (cos + 1) / 2          # [0.8, 1.2]
```

`relevance_score` and `evidence_score.final` are multiplied and clamped to `[0, 1]`,
`components.context_cosine` is `max(cos, 0)`, and the explanation gains `ctx=<cos>`. The list is
re-sorted. A cosine can move a result a couple of places; it cannot make a lexically empty page win.

This runs **before** reranking: a configured reranker is a stronger opinion and overwrites
`relevance_score`, while `context_cosine` stays as the record of what the semantic pass saw.

Cost is one embedding per result plus one for the query, which is why it is off by default. A failure
keeps every score and sets `warning` (`context ranking unavailable; scores kept`), the same rule the
reranker follows.

**Divergence.** The reference's context rank compares results against an *agent context* vector. This
build has no agent context, so the component measures query↔result closeness instead. The field name
is the reference's; what it means here is stated in `docs/spec/` and in the explanation suffix.

## Not covered

- **A bundled model.** No ONNX runtime, no download, no warmup probe at startup. The service is the
  caller's.
- **A native vector index.** The scan is brute force. At personal-cache scale the difference is
  microseconds; at millions of rows it would not be, and that is the point at which this decision
  would need revisiting.
- **Per-request model selection.** The install has one embedding space, like it has one reranker.
- **Embedding `search_cache` answer sets.** Only page bodies are embedded; `find-similar` and the
  hybrid cache leg read pages.

## Acceptance

| pin | means |
|---|---|
| no endpoint → no client, no request, no table writes | the keyless default |
| vectors come back in input order, index or position | `client::tests` |
| malformed answers are errors, not partial batches | `client::tests` |
| the provenance id includes the endpoint | `client::tests` |
| a width mismatch is refused on write and skipped on read | `store::vectors` |
| a stale content hash is not current | `store::vectors` |
| a current vector is skipped unless `--force` | `store::vectors` |
| pages are embedded, failures counted, the run continues | `backfill::tests` |
| a vector-only hit comes back with its body | `cache_tool::tests` |
| a page on both legs outranks one on either | `cache_tool::tests` |
| `context_cosine` is set and the multiplier is bounded | `orchestrator::tests` |
| a failed semantic pass keeps scores and says so | `orchestrator::tests` |
