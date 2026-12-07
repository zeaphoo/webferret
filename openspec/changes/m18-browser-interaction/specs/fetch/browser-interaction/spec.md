# Spec Delta — fetch/browser-interaction

## Purpose

Acting on a rendered page: actions, screenshots, and a session the caller already has.

## ADDED Requirements

### Requirement: Actions run in order before the body is read

`fetch` SHALL accept an ordered `actions` list (`click`, `type`, `wait`, `wait_for`, `scroll`,
`screenshot`), run it in the browser after the settle wait and before reading the body, and report one
`action_results[]` entry per action in request order.

#### Scenario: a failed selector
- **WHEN** a `click` action's selector never appears
- **THEN** that entry has `success: false` and the browser's error
- **AND** the remaining actions still run and the fetch still returns the page

#### Scenario: an unknown action type
- **WHEN** the list contains `{"type":"hover"}`
- **THEN** the request is refused as invalid input, naming the type
- **AND** no browser is launched

### Requirement: Waits are bounded

A `wait` SHALL be clamped to 10 seconds, a `wait_for` SHALL default to 5 seconds, and every other
action SHALL be bounded at 5 seconds.

#### Scenario: an impatient caller
- **WHEN** `{"type":"wait","ms":60000}` is sent
- **THEN** the action sleeps 10 seconds, not 60

### Requirement: Screenshots are full-page PNGs

`screenshot: true` SHALL add a base64 full-page PNG as `screenshot`; a `screenshot` action SHALL add
one to its own result. A capture the compositor cannot complete SHALL NOT be silently cropped.

#### Scenario: two moments
- **WHEN** a request carries two `screenshot` actions
- **THEN** each result carries its own PNG

### Requirement: `use_auth` borrows a configured session

`use_auth` SHALL install cookies and localStorage from `FERRET_AUTH_STATE_PATH`, or attach to
`FERRET_CDP_URL` when set. With neither configured it SHALL fail with `auth_unavailable` naming both
variables.

#### Scenario: no session configured
- **WHEN** `use_auth` is set and neither variable is
- **THEN** the call fails with `auth_unavailable`
- **AND** the failure is a machine failure, so it never settles a cache read

#### Scenario: a cookie the browser refuses
- **WHEN** the state file's cookies cannot be installed
- **THEN** the call fails with `auth_unavailable` rather than fetching anonymously

### Requirement: A DOM request bypasses the cache

Any of `actions`, `screenshot` or `use_auth` SHALL force the browser rung and skip a cached read.
`mode=cache` SHALL refuse all three by name. An authenticated read SHALL NOT be written to the cache.

#### Scenario: a cached page and a click
- **WHEN** `actions` is set and the page is already cached
- **THEN** the browser is launched anyway
- **AND** the stored row is not served
