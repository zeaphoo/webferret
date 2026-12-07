# The `fetch` view: one section, a character bound, and what a PDF becomes

`fetch` reads one URL; this document specifies what happens to the bytes after they arrive. The
ladder itself is in [`tiers`](../openspec/specs/fetch/tiers/spec.md) and the extraction in
[`extract.md`](extract.md). `crates/ferret-fetch/src/fetch_view.rs` implements the view.

## Request knobs

| knob | meaning |
|---|---|
| `mode` | `default` runs the ladder; `cache` serves the stored copy and never dials; `stealth` is recognised and refused |
| `section` | return only the section under this markdown heading |
| `section_index` | which match to take when several headings share the text (default 0) |
| `max_content_chars` | cut markdown at this many characters, preferring a boundary |
| `max_chars` | a hard character slice (kept for compatibility; prefer `max_content_chars`) |
| `max_tokens_out` | a cl100k token budget; wins over both character bounds |

Order: section → `max_content_chars` → `max_chars` → `max_tokens_out`. Each later bound applies to
what the earlier one produced.

## Sections

Headings are ATX headings: one to six `#`, a space, and non-empty text. Matching is:

1. exact, case-insensitive, over the heading text;
2. if no exact match satisfies `section_index`, substring, case-insensitive, in document order.

The section starts at the heading line and ends at the next heading of equal or **higher** level
(fewer or equal `#`), so a `## Install` section contains its `### Linux` child. The slice includes
the blank line before the next heading, which is what a line slice naturally produces.

**A section that is not found empties the body** and sets `metadata.section_matched: false`.
Returning the whole page would be the silent-failure shape the caller cannot detect. When it is
found, the markdown is the section and `section_matched` is `true`. The field is absent when no
section was asked for.

## Character truncation

`smart_truncate` keeps at most `max_chars` characters and appends
`"\n\n[... content truncated]"`. A paragraph break (`\n\n`) or heading (`\n#`) is preferred **only
when it falls in the last 30% of the head**; a tidy cut in the first third loses to a hard cut,
because tidiness is not worth most of the content the caller paid for. An empty `max_chars` (0)
returns the marker alone.

## `mode: cache`

Serve `url_cache`'s row — expired or not — through the ordinary cached payload shape
(`cached: true`, `cached_at`, `fetch_method: cache`). If there is no row, the failure is
`cache_miss` with a hint to fetch the page once first. It is deliberately a **machine** failure: the
page may be reachable, and caching the miss would be wrong.

## `mode: stealth`

Read statically first, then escalate into a **fingerprint-hardened** browser when the body is thin or
a challenge shell. Unlike `render_js`, it does not skip the cheap rung: the static attempt is what
tells the tool whether the wall is there at all. It bypasses the cache read — a stored wall is not a
way past one — and is specified in `stealth.md`.

## PDFs

A response is treated as a PDF when its declared content type contains `pdf` or its bytes start with
`%PDF`. Its text is extracted with `pdf-extract` and returned as markdown, with a content hash over
that text. A document with no extractable text, or one the extractor rejects, falls through to the
byte-serving path (the body as lossy text) rather than failing the fetch: the page was read, and the
text is what could not be recovered.

## Acceptance

| pin | means |
|---|---|
| a found section replaces the body and marks `section_matched: true` | section |
| a missing section empties the body and marks `false` | no silent full-page fallback |
| a child heading stays inside its parent section | the level rule |
| a boundary in the last 30% is taken; one in the first third is not | smart truncation |
| `mode=cache` with no row is `cache_miss` | the machine-failure rule |
| `mode=stealth` starts static and escalates into the hardened session | the mode's contract |
| a PDF's text is the markdown | `fetch_pdf` integration test |
| an unreadable PDF falls back to bytes, not an error | same suite |
