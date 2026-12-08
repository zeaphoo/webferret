# Tasks — site extractors

## 1. The layer

- [x] 1.1 `site::{Outcome, SitePage, Extractor}` plus the registry, host matchers, markdown/parse
      helpers. — `crates/ferret-fetch/src/site/mod.rs`
- [x] 1.2 `extract::extract` tries the layer first; a hit scopes title/markdown/links/images and sets
      `extractor: site:<name>`.

## 2. The shapes

- [x] 2.1 `github`: issue/PR, blob (embedded payload → code cells), repository README.
- [x] 2.2 `stackexchange`: accepted-first, then by votes; tags; votes.
- [x] 2.3 `docs`: MDN + Docusaurus/MkDocs/Sphinx/GitBook profiles as data.
- [x] 2.4 `reddit`: thread, comments by score, block phrases.
- [x] 2.5 `youtube`: bounded JSON-blob scan, chapters, safe caption tracks, empty transcript.
- [x] 2.6 `amazon`: listing summary and robot-check phrases.

## 3. Wire

- [x] 3.1 `ExtractMode::Site` and `extract_tool::site` (hit / miss / block).
- [x] 3.2 `FetchOutput.extractor` on both rungs, plus the CLI mode name and the MCP description.

## 4. Docs and tests

- [x] 4.1 `docs/spec/site-extractors.md`; extract-modes §7b, protocol, spec index.
- [x] 4.2 28 fixtures in `site/tests.rs`; ledger entry and five known-imperfect notes.

## Gate

`cargo test --workspace` green, snapshot regression unchanged (no existing capture gains a field),
clippy clean, fmt clean.
