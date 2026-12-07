# Tasks — fetch view

## 1. Pure text operations

- [x] 1.1 `ferret-core::text`: heading parsing, section extraction (exact then substring, level-based
      end), `smart_truncate` with the 70% boundary rule.
      — `cargo test -p ferret-core --lib text`.
- [x] 1.2 `ferret-fetch::fetch_view::apply`: section then character bound, `section_matched`.
      — `cargo test -p ferret-fetch --lib fetch_view`.

## 2. Modes

- [x] 2.1 `FetchMode` (`cache`, `default`, `stealth`) in core, with `parse`/`as_str`.
- [x] 2.2 `Fetcher::cache_only`: stored row (stale allowed) or `cache_miss`.
      — `cargo test -p ferret-mcp --test fetch_params`.
- [x] 2.3 `stealth` refused on both surfaces with a reason naming `render_js`.
      — same suite plus a manual CLI exit-code check.

## 3. PDFs

- [x] 3.1 Declared-type and magic-byte detection; text extraction; byte fallback.
      — `cargo test -p ferret-fetch --test fetch_pdf`.
- [x] 3.2 `pdf-extract` added to the workspace and the fetch crate.

## 4. Surfaces

- [x] 4.1 MCP: `mode`, `section`, `section_index`, `max_content_chars`; view applied to the typed
      payload before `max_chars`/`max_tokens_out`.
- [x] 4.2 CLI: the same flags, the same refusals, exit 2 for usage and 1 for a tool failure.

## 5. Docs

- [x] 5.1 `docs/spec/fetch-view.md`, README/protocol/OpenAPI/MCP descriptions.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean.
