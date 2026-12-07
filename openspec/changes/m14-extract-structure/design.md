# Design — structured, brand and named-shape extraction

## Two new modules, one dispatch point

`extract_tool` already owns the request, the envelope and the table extractor. The composing modes
go in `extract_modes` (structured + brand) and the known shapes in `named_schema`, both called from
`extract_tool::run`. That keeps the mode switch in one place and lets each module be tested against
HTML without a fetcher.

`Extracted` gains one variant, `Json(Value)`, because these answers are objects with a mode-decided
shape — the same reason `data` is a `serde_json::Value` on the wire. `into_data` is the only place
that knows this, so the envelope code stays shape-agnostic.

## Structured is composition, not a second extractor

`structured.tables` is the **same** table extractor the `tables` mode runs; the refactor exposes
`table_list` so both share it. JSON-LD is the same flattened reader `metadata` uses. Definitions,
chart hints and key-value pairs are new, because nothing else surfaces them. That matters for
consistency: a caller comparing `mode: tables` with `mode: structured` must see the same tables.

## Brand's honesty rules

- `name` is never the `<title>` tail: it is a JSON-LD/site-name/logo-alt source or absent.
- A favicon never promotes to `logo_url`. A page that declares only a favicon gets
  `favicon_url` and no logo.
- Colours come from brand-like custom properties only, and the provenance says `css-vars`.
  `palette-extraction` is a value the reference defines; this build never emits it, because it
  never fetches an image inside `extract`.
- Fonts carry which of `css-vars`, `inline-style` or `google-fonts-link` produced them.

The conventional `/favicon.ico` fallback is the reference's documented last resort, so a source-less
page still returns exactly one field.

## Named shapes are tables of sources

Each shape is a small function with the same structure: JSON-LD node first, then metadata/DOM.
Required fields decide existence: `Recipe` needs a name and at least one ingredient or instruction,
`EventListing` needs a name and a start date, `CodeSnippet` needs 30 characters of code. `Product`
emits `price` only with both amount and currency, and `rating` only with both value and count —
half a pair is not a fact.

`named_schema` requires `mode: schema`, and an unknown name is refused before the fetch with the
list of seven. The reference ignores a stray `named_schema`; refusing is the honest version of
"nothing happened".

## Divergences

| # | divergence | reason |
|---|---|---|
| D-14.1 | no palette extraction; `colors` never says `palette-extraction` | no second request inside `extract` |
| D-14.2 | `named_schema` without `mode: schema` is refused, not ignored | a silent no-op is the failure this project keeps refusing |
| D-14.3 | `Article.body` comes from the readability pipeline, not a separate writer | one extraction of the page, not two |
