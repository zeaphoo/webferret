# `diff`: two texts, one honest answer about what changed

## Why

`diff` is the smallest of the remaining tools and the one three others depend on: `watch`
asks whether a page changed, `cache --check-changes` builds a report out of the same
answer, and `find-similar` compares documents. Getting the comparison right once is what
keeps those three from each inventing their own.

It is also a pure function of two texts, which makes it the first tool in this project that
can be compared against the reference **without a network**. The capture uses inline
markdown for exactly that reason: a fixture that fetched a page would be testing the page.

## What changes

- **Six captures** of the reference's diff over inline text (`parity/fixtures/diffs.json`),
  covering a modified line plus an addition, an identical pair, a diff from empty, sectioned
  markdown, a word-level request, and a summary-only request.
- **`diff` joins the contract pipeline** as the fifth tool: the shape check covers 90
  captures.
- **The engine**: a packed LCS table, an edit script, the reference's pairing of adjacent
  delete+insert runs into "modified" (git's semantics), character counting, a unified diff
  with grouped `@@` hunks and a two-line context, and hunk output at line and word
  granularity.
- **A `ferret diff --old … --new …` command** and an MCP tool, with `old`/`new` sides taken
  either from inline markdown or from a cached URL.

## What is explicitly NOT covered

- **`granularity: section`**, which diffs within markdown headings. The reference's section
  splitter is 100 lines of heading detection and its hunks carry `section_title`; named as
  unimplemented rather than approximated, because a section diff that silently falls back to
  lines reads as a section diff.
- **The line and token caps** (`DIFF_LINE_CAP = 5000`, `DIFF_TOKEN_CAP = 50_000`) and the
  `truncated` flag with its approximate summary. A diff over 5000 lines is a memory event
  the reference protects against; this port has no cap yet and says so.
- **The `content_hash` shortcut** on the old side, which lets a caller assert "this is the
  version I saw" without sending the text.

## Parity layer this change is accountable for

**Shape parity**, and unusually it can go further: `the_captured_diffs_reproduce` runs all
six fixtures through the port and compares the whole payload, because the input is text
rather than a page. A failure there is a defect in the engine, not in the web.
