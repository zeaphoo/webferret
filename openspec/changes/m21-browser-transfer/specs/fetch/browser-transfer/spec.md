# Spec Delta — fetch/browser-transfer

## Purpose

Attaching files, dragging, and taking downloaded files; writing an authenticated session back.

## ADDED Requirements

### Requirement: Upload sets a file input's files

`actions[type: upload]` SHALL take a selector and file paths, refuse a missing path by name before
the browser is involved, and set the input's files through the DOM domain.

#### Scenario: a missing file
- **WHEN** `upload` names a path that is not a file
- **THEN** that action fails with `upload file not found: <path>`
- **AND** the remaining actions still run

### Requirement: Drag dispatches HTML5 drag events

`actions[type: drag]` SHALL dispatch `dragstart`, `dragenter`, `dragover`, `drop` and `dragend` with
one shared `DataTransfer` from the `from` element to the `to` element.

#### Scenario: a drop listener
- **WHEN** the target listens for `drop`
- **THEN** the listener runs with the source's `DataTransfer`

### Requirement: Download returns the file a click produced

`actions[type: download]` SHALL allow downloads into a directory of its own, click the selector, poll
for a complete file (ignoring `.crdownload`) for at most 10 seconds, and report
`{filename, bytes, base64}`. The download policy SHALL be restored afterwards.

#### Scenario: a click that navigates
- **WHEN** no file appears within the budget
- **THEN** the action fails with "no download appeared", naming the selector and the budget

### Requirement: Session write-back is opt-in and atomic

With `FERRET_AUTH_WRITE_BACK=1`, a successful `use_auth` fetch SHALL write every context cookie plus
the known origins' local storage to `FERRET_AUTH_STATE_PATH`, via a temp file and rename with
owner-only permissions. Without the flag, or with `FERRET_CDP_URL`, nothing SHALL be written.

#### Scenario: the flag is off
- **WHEN** a `use_auth` fetch succeeds and write-back is not enabled
- **THEN** the state file is unchanged
