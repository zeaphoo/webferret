# Research: a question in, cited evidence out

## Why

`research` is the ninth of ten tools and the first that is not a lookup. Everything it needs
already exists — the engine roster, the fetch ladder, extraction, the token counter, the diff-era
discipline about what a payload claims — and what it adds is the middle: a question becomes
several sub-queries, their results become one ranked candidate set, that set is *gated* (URL shape,
content thinness, and whether the reranker even likes it), the survivors are fetched, and what
they say becomes a brief with per-claim provenance.

It is also the tool where the honest thing to do is the most interesting: the reference's report
has three rungs — host LLM sampling, a local model, and a deterministic brief — and this build has
none of the first two. So the third rung *is* the tool, and the wire says `sampling_supported:
false` rather than pretending a report came from a model.

## What changes

- **`ferret-research`**, a new crate: decomposition (`decompose.rs`), the ranking stack research
  needs (`rank.rs` — merge-on-URL, consensus/authority/recency boosts), the three gates
  (`validation.rs`), the brief (`brief.rs`), its renderer (`render.rs`), and the pipeline.
- **The `research` tool** on MCP and CLI, with the reference's validation, error envelope and
  `max_tokens_out`/`include_full_markdown` budgets.
- **`evidence[]`**: one quote per fetched source with a `sha1(url#offset)` citation id — the
  reference's own scheme, so the same quote carries the same id in both implementations.
- **8 captures**, taking shape parity from 119 to **126 files**.
- Two defects found while doing this, both fixed:
  - **The cache silently stopped hitting under concurrency.** The reference gets a 5000 ms
    `busy_timeout` from better-sqlite3's default; rusqlite's is 0, so a read that met a held lock
    failed instantly and the search path treated that as "no cached answer" and dispatched. It
    showed up as a cache test failing one run in seven.
  - **`derive-contract.mjs` could derive a contract from a half-finished capture set**, which is
    how the first pass of this change produced types narrower than the wire (`brief.sections.
    comparison` missing entirely, `sources[].content_completeness` absent). It now refuses to run
    when a fixture has no golden file.

## Explicitly not covered

- **LLM synthesis** (host sampling and the local model). The ladder's middle and top rungs are
  absent, named on the wire, and the deterministic brief is documented as the whole path.
- **The cross-encoder reranker.** Its absence has one consequence worth stating: the score floor
  (`score < 0`) can never fire on rank-derived scores — which is also true of the reference's own
  keyless path, so this is the reference's behaviour rather than a divergence.
- **`citation_graph`** — only built when an LLM wrote the report, which cannot happen here.
- **`schema`, `stream` and `citation_format`** inputs; `mode`-style knobs the reference's schema
  carries and this port refuses by omission.

## Parity claimed

**Shape parity only.** The report is built from live sources, and on this host the two
implementations do not see the same web: every captured research run returned decoy pages
(`justfit.app`, `reddit.com/r/BingQuizAnswers`, `groups.google.com`) because the reference's
engines answer a datacenter egress with location spam. Comparing report text across that would
compare two corpora. What *is* compared: the error sentences (character for character), the wire
shape over 126 captures, and the deterministic stages — decomposition, the gates, the brief's
structure — by unit test.
