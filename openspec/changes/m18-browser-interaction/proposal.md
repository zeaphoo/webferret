# Proposal — m18: browser interaction

## Why

The browser rung renders a page and hands back its HTML. That reads a page; it cannot *use* one. A
search form, a "load more" button, a cookie wall, or a page behind a login all need the same thing:
act on the DOM before reading it, and say what happened.

The reference ships `actions`, `screenshot` and `use_auth`. This build shipped the rung and none of
the interaction, so `render_js` was the only way to reach a page that needed a click.

## What Changes

- `actions`: ordered `click`, `type`, `wait`, `wait_for`, `scroll`, `screenshot`, run after the settle
  wait and before the body is read; `action_results[]` reports each one.
- `screenshot`: a full-page PNG, base64, at request level and per `screenshot` action.
- `use_auth`: a Playwright storage-state file (cookies + localStorage) or an attach to a running
  Chrome over CDP. Neither configured is `auth_unavailable`, a machine failure naming both variables.
- Any of the three forces the browser rung and bypasses a cached read; `mode=cache` refuses all three.
- An authenticated read is never written to the cache.
- A new machine-failure code, `auth_unavailable`, mapped to 503 like its class.

## What is NOT covered

- **Copying a Chrome profile.** Attach over CDP instead; a profile is unrelated secrets at rest.
- **Downloads, file upload, drag.** No action models them.
- **Writing session state back.** A run's cookies die with its temporary profile.
- **Stealth hardening.** `mode=stealth` stays refused; actions do not pretend to be a fingerprint.

## Accountability

- **Snapshot regression**: unchanged. `action_results` and `screenshot` are optional and absent when
  unasked, which is every capture.
- **Unit tests**: action wire shape and budgets, storage-state parsing and refusals, DOM-request
  routing.
- **Browser tests**: `tests/browser_actions.rs`, `#[ignore]`d because they launch Chrome — action
  order and effect, PNG capture at both levels, and a cookie reaching a local origin.
- **New error code**: `auth_unavailable` joins the machine-failure class, so REST returns 503 by the
  same rule as `browser_unavailable` and a cached read can never settle on it.
