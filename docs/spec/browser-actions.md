# Browser interaction: actions, screenshots, and a borrowed session

Three fetch options turn the browser from a renderer into a small remote control:

| option | what it does |
|---|---|
| `actions` | an ordered list of `click`, `type`, `wait`, `wait_for`, `scroll`, `screenshot` |
| `screenshot` | a full-page PNG of whatever the page looks like after the actions, base64 |
| `use_auth` | run the navigation inside a session the caller already has |

All three **force the browser rung**: an HTTP response has no DOM to click, and a stored body cannot
be screenshotted. All three also bypass the cache *read*, for the same reason; the cache is still
written afterwards (unless `use_auth` is set — see below).

## Actions

```json
"actions": [
  {"type": "type",   "selector": "#q", "text": "postgres logical replication"},
  {"type": "click",  "selector": "#search"},
  {"type": "wait_for", "selector": ".result", "timeout": 8000},
  {"type": "scroll", "direction": "down", "amount": 600},
  {"type": "screenshot"}
]
```

They run **in order, after navigation and the settle wait, before the body is read**: the body the
caller gets is the one their actions produced.

| action | meaning | budget |
|---|---|---|
| `click` | click the first element matching the selector | 5 s |
| `type` | focus the first match and type the text into it | 5 s |
| `wait` | sleep; capped at 10 s | its own value |
| `wait_for` | poll until the selector exists | `timeout`, default 5 s |
| `scroll` | scroll one viewport (or `amount` px) in `direction`, default `down` | 5 s |
| `screenshot` | capture a full-page PNG; base64 in this action's result | 5 s |
| `upload` | set a file input's files from paths on this host | 5 s |
| `drag` | dispatch an HTML5 drag from one selector to another | 5 s |
| `download` | click a selector and return the file the click produced | 10 s + 5 s |

`click`, `type` and `wait_for` **poll** for the selector every 100 ms. A single `find_element` on a
page still rendering is a race, not a selector.

### A failed action is recorded, not fatal

`action_results[]` carries one entry per action, in request order:

```json
{"action_index": 1, "type": "click", "success": false,
 "error": "no element for #search within 5000ms: Node not found"}
```

The run continues after a failure, and the fetch succeeds: the page may still be worth returning, and
a selector that moved should not cost the caller the body. The error is the browser's own sentence.

An **unknown action type** is different: it is refused when the request is parsed (400 /
`invalid_input`, naming the offending type), because a caller who wrote `hover` has a typo, and a
per-action error would look like a page problem.

### After the actions

The session waits up to **2 s** for the DOM to settle again — a click can replace the whole
document — then reads the body. That wait is bounded rather than the full settle budget, so an
interactive fetch does not pay a second full settle.

## Upload, drag, download

`upload` resolves its paths before the browser sees them: a missing file is the action's error
(`upload file not found: …`), not a browser message about a path the caller cannot see. The files are
set through the DOM domain (`DOM.setFileInputFiles`), so the input's own `change` handler fires.

`drag` dispatches `dragstart` → `dragenter` → `dragover` → `drop` → `dragend` with one shared
`DataTransfer`. That is what a page listening for HTML5 drag events expects. It is **not** a mouse
trajectory: a canvas or map widget driven by pointer coordinates will not respond, and that boundary
is deliberate rather than hidden.

`download` allows downloads into a directory of its own, clicks the selector, and polls for a complete
file (Chrome's in-progress `.crdownload` sidecars are ignored) for up to 10 seconds. The result carries
`{filename, bytes, base64}`. The temporary directory is removed afterwards, and the browser is put
back to denying downloads so a pooled session does not silently accept one later. A click that
navigates instead of downloading is reported as "no download appeared", in that action's `error`.

## Screenshots

`screenshot: true` adds `screenshot` (full-page PNG, base64) to the payload. A `screenshot` **action**
adds one to its own entry, so a caller can capture two moments in one run.

Chrome has no `fullPage` switch: the scrollable size is read with `Page.getLayoutMetrics` and used as
the capture clip. A page too large for the compositor is a browser error, reported in that action's
`error` (or, for the request-level screenshot, absent from the payload with a warning in the log). A
caller that asked for a screenshot and got content but no `screenshot` key should treat the capture
as failed.

`--screenshot-out PATH` on the CLI writes the decoded PNG bytes as a convenience; the payload keeps
the base64, which is the wire shape.

## `use_auth`: borrowing a session

Two sources, and no silent third:

| variable | source |
|---|---|
| `FERRET_AUTH_STATE_PATH` | Playwright storage-state JSON: `{cookies:[…], origins:[{origin, localStorage:[…]}]}` |
| `FERRET_CDP_URL` | a running Chrome's DevTools endpoint (`ws://…` or `http://host:port`) |

The file's cookies go in with `Network.setCookies`; its localStorage goes in with
`DOMStorage.setDOMStorageItem`, keyed by security origin, which needs no navigation. A cookie with no
name, or an origin with no origin, is an error naming the file and the index: a session that silently
starts empty looks exactly like a login wall.

`FERRET_CDP_URL` wins when both are set: attaching to a live Chrome borrows the human's session and
copies nothing.

**There is no "copy my Chrome profile" path.** A profile is hundreds of megabytes of unrelated
secrets, and copying it is a data-handling decision this tool does not make on a caller's behalf.

### Rules

- Neither source configured → `auth_unavailable`, hint naming both variables. A **machine failure**:
  the page is readable once the session exists, so caching the refusal would hide the fix.
- The state file missing or malformed → `auth_unavailable`, naming the file.
- Cookies failing to install → `auth_unavailable`. Without them the request is anonymous and the
  login wall would be reported as a page property.
- A single localStorage item the browser refuses is logged and skipped: app state degrades, a
  session does not.
- **An authenticated read is never written to the cache.** The body may be a logged-in view, and the
  cache is shared by every later caller of that URL.
- `use_auth` with `mode=cache` is refused: a stored copy is not a session. So is `actions` or
  `screenshot` with `mode=cache`, and the refusal names all three.

### Writing the session back

With `FERRET_AUTH_WRITE_BACK=1`, a successful `use_auth` fetch writes the live session back to
`FERRET_AUTH_STATE_PATH` before closing the browser: every cookie in the context (via
`Storage.getCookies`) plus the local storage of the origins the file already listed. The file is
written through a sibling temp file and renamed, with owner-only permissions, so a crash cannot leave
a truncated cookie jar.

Off by default: silently rewriting a credentials file is a surprise. With `FERRET_CDP_URL` there is
nothing to write — an attached Chrome owns its own cookies, and exporting them would need a path the
caller never named. A write failure is logged and never fails the fetch: the page was read.

## Not covered

- **Downloads larger than memory.** The file is read whole into `base64`. A very large download is
  bounded by the process, not by a streaming API; there is no `download_url` handle.
- **Native pointer drags.** `drag` synthesises HTML5 events; pointer-driven widgets are out of scope.
- **Multiple files per download action.** One click, one file: a page that produces several is not
  modelled.
- **Stealth after actions.** `mode=stealth` hardens the *session* (`stealth.md`); it is not an
  action. An action list can be combined with it, and the fingerprint applies to the page the
  actions run on.
- **Automatic session persistence.** The write-back is opt-in and only for a state file; a run
  without `FERRET_AUTH_WRITE_BACK` still discards its temporary profile's cookies.
- **Request-level retry on `auth_unavailable`.** The caller fixes the configuration and asks again.

## Acceptance

| pin | means |
|---|---|
| `actions` deserializes from the wire shape, `scroll.direction` defaults to down | `action::tests` |
| an unknown action type is refused by name | `action::tests` |
| `wait` is clamped to 10 s; a wait budget covers its own sleep | `action::tests` |
| every action's `type_name` is the wire value | `action::tests` |
| a Playwright state file parses cookies, `-1` expiry, and localStorage | `auth::tests` |
| a missing/malformed file, a nameless cookie and an origin-less entry are refused | `auth::tests` |
| a request that needs a DOM starts at the browser rung | `lib::tests::a_dom_request_skips_the_cheap_rungs` |
| actions run in order and the body reflects them | `tests/browser_actions.rs` (ignored: needs a browser) |
| a screenshot is a PNG, both action-level and request-level | `tests/browser_actions.rs` (ignored) |
| an upload reaches the input, a drag reaches the target, and the downloaded bytes match the served file | `tests/browser_actions.rs::upload_drag_and_download_actions_run` (ignored) |
| a storage-state cookie reaches the origin, and the session can be read back | `tests/browser_actions.rs` (ignored) |
| a written state round-trips through the reader | `auth::tests::a_written_state_round_trips_through_the_reader` |
