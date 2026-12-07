# Tasks — browser interaction

## 1. Wire types

- [x] 1.1 `BrowserAction`, `ActionResult`, `ScrollDirection` with schemars.
- [x] 1.2 `FetchOutput.action_results` / `.screenshot`, both optional.
      — `cargo test -p ferret-core`.

## 2. Execution

- [x] 2.1 `ferret-fetch::action`: polling waits, clamped sleeps, scrolling, full-page capture.
- [x] 2.2 Session: `fetch_with_actions`, bounded re-settle, request-level screenshot.
      — `cargo test -p ferret-fetch --lib action`.
- [x] 2.3 Fetch: actions/screenshot/use_auth force the browser rung and bypass the cached read.
      — `lib::tests::a_dom_request_skips_the_cheap_rungs`.

## 3. Auth

- [x] 3.1 `ferret-fetch::auth`: storage-state parsing and CDP installation.
      — `cargo test -p ferret-fetch --lib auth`.
- [x] 3.2 Config: `auth_state_path`, `cdp_url`, validation.
- [x] 3.3 `auth_unavailable` error code in the machine-failure class; 503 pinned.
- [x] 3.4 `mode=cache` refuses actions/screenshot/use_auth; authenticated reads are not cached.

## 4. Surfaces + docs

- [x] 4.1 MCP `FetchParams` and REST (same schema) carry the three knobs.
- [x] 4.2 CLI: `--actions`, `--screenshot`, `--screenshot-out`, `--use-auth`.
- [x] 4.3 `docs/spec/browser-actions.md`; protocol presence/enums; README.
- [x] 4.4 Ignored browser tests for order/effect, PNG, and cookie delivery.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean.
