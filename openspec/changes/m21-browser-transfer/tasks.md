# Tasks — transfer actions and session write-back

## 1. Actions

- [x] 1.1 Wire types: `upload`, `drag`, `download`, `DownloadedFile`.
- [x] 1.2 Execution: DOM upload, HTML5 drag, download with a bounded poll and policy restore.
      — `cargo test -p ferret-fetch --lib action` (shape) and
        `tests/browser_actions.rs::upload_drag_and_download_actions_run` (ignored).
- [x] 1.3 Payload: `action_results[].download`.

## 2. Write-back

- [x] 2.1 `auth::snapshot` + `auth::write_state` (temp + rename, 0600).
      — `auth::tests::a_written_state_round_trips_through_the_reader`.
- [x] 2.2 `BrowserSession::snapshot_auth_state`; fetch calls it after a successful `use_auth`.
- [x] 2.3 Config `auth_write_back` (default off).
- [x] 2.4 Ignored browser test reads the session back.

## 3. Docs

- [x] 3.1 `browser-actions.md` sections, protocol enums/fields, README.
- [x] 3.2 Ledger entry and known-imperfect notes.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean.
