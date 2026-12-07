# Tasks — structured, brand and named extraction

## 1. Structured (offline)

- [x] 1.1 `table_list` refactor so `structured.tables` and `mode: tables` share one extractor.
      — `cargo test -p ferret-fetch --lib extract_tool`.
- [x] 1.2 Definitions, chart hints, key-value pairs (microdata, data attributes, comparison grid,
      text pattern), with caps and dedup.
      — `cargo test -p ferret-fetch --lib extract_modes`.
- [x] 1.3 `mode: structured` dispatch.
      — same suite.

## 2. Brand (offline)

- [x] 2.1 JSON-LD/OG/DOM sources for name, tagline, description, logo, favicon and OG image.
      — `extract_modes::tests`.
- [x] 2.2 Brand-like CSS custom properties → colours; CSS vars / inline styles / Google Fonts →
      fonts; anchors and `sameAs` → social links; provenance.
      — same suite.
- [x] 2.3 A favicon never becomes a logo; a source-less page invents nothing but the conventional
      favicon.
      — same suite.
- [x] 2.4 `mode: brand` dispatch.

## 3. Named shapes (offline)

- [x] 3.1 Seven shapes with JSON-LD and metadata/DOM paths; required fields decide existence.
      — `cargo test -p ferret-fetch --lib named_schema`.
- [x] 3.2 `named_schema` validation: known name, requires `mode: schema`, refusal lists the seven.
      — `cargo test -p ferret-mcp --test extract_params`.
- [x] 3.3 CLI `--named-schema` with the same refusals and exit code 2.
      — manual: `ferret extract … --mode schema --named-schema Widget` exits 2.

## 4. Schema spelling

- [x] 4.1 `schema` without `named_schema` keeps the notice, now naming `named_schema` and the
      modes that work.
      — `extract_tool::tests::json_schema_extraction_is_still_refused…`.

## 5. Docs and surfaces

- [x] 5.1 `docs/spec/extract-modes.md` gains structured, brand and named-shape sections.
- [x] 5.2 MCP/CLI/OpenAPI/README descriptions stop claiming the modes are unimplemented.
- [x] 5.3 `docs/protocol.md` extract row and mode set.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean.
