# Proposal — m14: structured, brand and named-shape extraction

## Why

`extract` answers three questions — metadata, one selector, every table — and refuses three modes by
name. Two of those refusals are no longer honest: `structured` and `brand` are deterministic DOM
work with no model and no extra request, and `schema` has a second spelling (`named_schema`) that is
a fixed heuristic per known shape.

The reference implements all three; the port's refusals were a statement about what had not been
built, not about what cannot be built.

## What Changes

- **`mode: structured`** returns tables, `<dl>` definitions, JSON-LD, chart hints and key-value
  pairs in one object.
- **`mode: brand`** returns name, tagline, description, logo, favicon, OG image, brand colours,
  fonts and social links, with provenance for the three sourced families. A favicon never becomes a
  logo, and no palette is extracted (that would be a second request inside `extract`).
- **`mode: schema` + `named_schema`** extracts one of seven known shapes — Article, Recipe, Product,
  CodeSnippet, Paper, EventListing, JobPosting — JSON-LD first, metadata/DOM second.
- **`named_schema` without `mode: schema`** is refused, as is an unknown shape name.
- **`schema` without `named_schema`** — a caller-supplied JSON Schema — stays refused, with a notice
  that names the working spellings.

## What is NOT covered

- **A caller-supplied JSON Schema.** No schema resolver, no model fallback.
- **Palette extraction.** No logo download, no quantiser.
- **Microdata/rdfa named-shape extraction.** Named shapes read JSON-LD and the page's metadata/DOM.
- **Site-specific extractors** (GitHub, MDN, YouTube, …). Those are a later change.

## Accountability

- **Snapshot regression**: unchanged; no wire field is added or renamed.
- **Unit tests**: `extract_modes` (structured composition, brand provenance and the favicon rule,
  no-source pages), `named_schema` (all seven shapes, JSON-LD and fallback paths), the existing
  extract-mode suite.
- **Parameter tests**: `ferret-mcp/tests/extract_params.rs` for the two refusals that must happen
  before a fetch.
