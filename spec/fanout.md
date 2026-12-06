# Fan-out: what is actually sent to the engines

Two shapes of "more than one request", both bounded on purpose: a variant is one more request to
every engine in the pool, so the budget is the design, not a tuning knob.

## A query list

The tool surface accepts a string or an array of strings. An array means *hedge these phrasings at
once*: every engine is asked every query, and the ranked lists are fused.

Normalisation, when an array arrives:

- trim each entry, drop empty ones
- de-duplicate on a case- and whitespace-insensitive key — `["Rust async", "rust  async"]` is one
  question
- keep the **first** spelling, which is what the caller wrote first and what the response echoes

The display form joins the surviving queries with ` | `. That is the string the response reports and
the cache keys on, so it must be derived from the list and never the other way round.

## Variants of one query

At most two extra dispatches, in this order, and only for a single-query call:

1. **The bare error token.** When the query contains a quotable code token, ask the engines for the
   token alone. Engines answer `ERR_MODULE_NOT_FOUND` with the fix and the whole sentence with blog
   posts about something else.
2. **The quoted compound term.** When the query contains a compound token, send a second copy with
   that token in double quotes, because an engine drops the hyphen and searches the dominant word —
   `sqlite-vec` becomes `sqlite`.

Rules:

- The two are **mutually exclusive**: if the error-token variant fires, the compound one is
  suppressed. The bare token is the recall lever that works for an error, and quoting a compound
  inside the sentence anchors the wrong words.
- A variant identical to the original is not dispatched. Neither is one already in the list.
- An `images` query gets no variants: its results are a different shape, and a quoted compound is not
  how anybody searches for a picture.
- An empty query gets none.

## What counts as a compound token

Recognised by **shape alone**, with no lexicon — all three are high-IDF by construction, which is why
quoting one is worth a dispatch and quoting an ordinary word is not:

| shape | example | exclusion |
|---|---|---|
| hyphenated | `sqlite-vec` | a date (`2026-06-12`) has no letter |
| `snake_case` | `rrf_k` | |
| two or more letters then digits | `fts5`, `vec0` | `v18` — one letter then digits is an abbreviation |

A token is at least three characters, lowercased for comparison, and the list is capped at 16 so a
pathological input cannot drive a long loop. Surrounding punctuation is trimmed before the shape
test, so `(fts5)` is a compound.

## Quoting

The token is wrapped where it appears as a **whole whitespace-separated word**, first occurrence only,
and each token is quoted once. Both halves of that rule matter:

- Requiring whitespace (rather than "not alphanumeric") is what makes an already-quoted token a
  no-op: `"sqlite-vec"` is not quoted again.
- Locating the word in the *original* string is what keeps the byte offsets valid. Lowercasing does
  not preserve byte length (`İ` is two bytes, its lowercase form three), so offsets taken from a
  lowercased copy do not address the original.

The quoted token keeps its original case: `check FTS5 support` becomes `check "FTS5" support`.

## Acceptance

| pin | means |
|---|---|
| `["  Rust async ", "rust  async", "RUST ASYNC", ""]` → one entry, `Rust async` | trim, dedup, first spelling |
| two different queries survive in order | no re-sorting |
| `["a","b"]` → `a \| b` | the display form |
| `fix ERR_MODULE_NOT_FOUND when importing` → `["ERR_MODULE_NOT_FOUND"]` | the bare token, alone |
| `sqlite-vec index size` → `["\"sqlite-vec\" index size"]` | the quoted compound |
| `rust async runtime` → no variants | an ordinary query fans out to nothing |
| `"sqlite-vec" size` → no variant | already quoted |
| `sqlite-vec` in the `images` vertical → no variants | the vertical abstains |
| `xfts5x` → no variant; `use fts5 here` → `use "fts5" here` | whole-word quoting |
| `check FTS5 support` → `check "FTS5" support` | original case kept |
| `İstanbul fts5` → `İstanbul "fts5"` | offsets stay valid across a length-changing lowercase |
| `rust 2026-06-12 v18` → no compounds; `e2e` → none | the shape exclusions |
