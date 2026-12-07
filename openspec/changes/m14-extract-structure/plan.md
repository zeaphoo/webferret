# Implementation plan — structured, brand and named extraction

## Slice 1 — the shape carrier

`Extracted::Json(Value)` and the `named_schema` field on the request. Small, compiled everywhere,
no behaviour yet.

## Slice 2 — structured

Composition of existing extractors plus three new collectors. Pure DOM; tests build HTML strings.

## Slice 3 — brand

Six source readers (JSON-LD, OG, icons, logos, CSS, social) and an assembly step that omits empty
fields. The fragile parts are CSS text gathering and social canonicalisation; both are unit-tested
against a single page that exercises every path.

## Slice 4 — named shapes

Seven small functions sharing two helpers (JSON-LD node lookup, author/string normalisation). Each
has a test with a JSON-LD source and, where the reference has one, a metadata fallback.

## Slice 5 — validation and docs

`named_schema` is checked before the fetch on both surfaces; the schema-without-name notice is
updated; docs stop describing the modes as absent.

## Risks

- **Invented brand fields.** Pinned by the no-source test and the favicon/logo separation.
- **A named shape that exists with no data.** Required fields decide existence; `None` produces the
  reference's "No <Shape> data found on page".
- **Divergent tables.** `structured.tables` reuses the `tables` extractor by construction.
