# Proposal — m21: upload, drag, download, and session write-back

## Why

The action list could click, type, wait, scroll and screenshot. Three interactions a page can need
were missing — attaching a file, dragging one element onto another, and taking the file a click
produces — and `use_auth` could only read a session, never update it after a login flow refreshed the
cookies.

## What Changes

- `actions[]` gains `upload {selector, files[]}`, `drag {from, to}` and `download {selector}`.
- `action_results[].download` carries `{filename, bytes, base64}` for a `download`.
- Upload paths are resolved before the browser sees them; drag dispatches HTML5 drag events;
  download clicks, polls for a completed file, and restores the download policy afterwards.
- `FERRET_AUTH_WRITE_BACK` (default off): a successful `use_auth` fetch writes cookies and the known
  origins' local storage back to `FERRET_AUTH_STATE_PATH`, atomically and owner-only.

## What is NOT covered

- **Native pointer drags.** HTML5 DragEvents only; a canvas widget driven by coordinates will not
  respond.
- **Streaming downloads.** The file is read whole into base64.
- **Multiple files per download action.** One click, one file.
- **Automatic write-back.** It is opt-in: silently rewriting a credentials file is a surprise.
- **Writing back an attached Chrome's session.** There is no file to write.

## Accountability

- **Snapshot regression**: unchanged; `download` is an optional field on an optional array element.
- **Tests**: the action enum's wire names, a written state round-trip, and an ignored browser test
  covering upload effect, drag delivery, downloaded bytes, and session read-back.
