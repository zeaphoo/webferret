# The browser session

One session is: launch, open a page, wait for it to settle, (optionally run the caller's actions and
capture a screenshot), read the rendered HTML, close. No tabs, no persistent profile.

Interaction — actions, screenshots, and `use_auth` — is specified in `browser-actions.md`; this file
covers the session those features run inside.

## Launch

A **fresh temporary profile per session**, under the system temp directory, named with the process id
and a monotonic stamp so two sessions in one process cannot collide. The directory is removed with the
session, including when the launch itself fails.

Inheriting a human's profile would hand this process their cookies and their logged-in state, which is
neither safe nor what a fetch is asking for.

The switches that keep Chromium quiet and self-contained:

| switch | why |
|---|---|
| `--remote-debugging-port=0` | the kernel picks the port, so two sessions never fight over one |
| `--no-first-run`, `--no-default-browser-check` | a first-run dialog would block the render |
| `--use-mock-keychain`, `--password-store=basic` | no keychain prompts, no secrets touched |
| `--disable-component-update`, `--disable-background-networking` | a fetch makes no requests it did not ask for |
| `--disable-gpu` | headless rendering does not need one, and a GPU probe can hang in a container |
| `--no-sandbox` | added **only** when the process is running as root: root in a container cannot use the sandbox, and the failure without the switch does not mention sandboxing |
| `--proxy-server=<scheme>://host:port` | added when a proxy is configured (`proxy.md`). Credentials are stripped: Chrome cannot take proxy auth on the command line |

A managed source contributes no extra switches; an external binary may carry its own, and they are
appended.

The **user agent is recorded, not enforced**: the browser is asked what it thinks it is, and the answer
goes into the session for diagnostics. A measured fact about this host's build is worth more than an
assumption about it.

## Options

`fetch_html` keeps the historical `(timeout, settle)` arguments. The clone uses
`fetch_html_with_options`, whose `RenderOptions` also carries:

| option | default | meaning |
|---|---|---|
| `allow_downloads` | `true` | a clone sets `false`, so Chrome never writes a binary to the user's Downloads directory |
| `scroll` | `false` | run one bounded scroll pass to trigger lazy content before reading the DOM |
| `overlay_css` | `None` | CSS installed in the live document before the snapshot; the clone uses it to hide known consent overlays that JavaScript can still re-create |

`fetch_with_actions` additionally takes the caller's action list and a screenshot flag; their order
inside the session is: settle → optional scroll → actions → a bounded re-settle (2 s) → screenshot →
read. The extra page a `use_auth` state is installed on is a throwaway: cookies and DOM storage
belong to the browser context, not to the page that installs them.

The HTTP page source is a separate source, not a browser option.

## Settling

`fetch_html` takes a **settle budget**, which is a ceiling and not a wait:

1. wait 300 ms for the first paint;
2. poll the document's `body.innerText.length` every 250 ms;
3. stop after two consecutive equal, non-zero samples, or when the budget is spent.

Why this shape: a fixed sleep would have to be the worst case for every page. Measured against a
search engine, 1.2 s of sleep produced only the navigation chrome and 6 s produced the results, so any
constant is wrong for one of those pages. Polling costs less on a static page and waits longer on a slow
one.

A **zero-length document never counts as settled**. A shell that never renders is exactly what the
caller needs to hear about, and calling it stable would turn "this page needs a browser" into "this page
is empty".

The time spent is logged, so "the tier was slow" and "the tier waited" are distinguishable.

## Reading and closing

Before navigation the session subscribes to `Network.responseReceived` and keeps the first `Document`
response. From it the result carries `status` and `content_type`. If the main document is not
`text/html`, `application/xhtml+xml`, or an unlabelled response, the render fails with
`RenderError::NotHtml` and the clone hands the URL to the asset policy. A navigation that Chrome
aborted because downloads are denied is checked the same way, so the answer is "this is a file", not
"this page is broken".

Chrome's `content()` is the `outerHTML` of `<html>`; the doctype is a sibling of `<html>` and is
therefore absent. The session reads `document.doctype`'s name, public id and system id, validates them,
rebuilds the exact source form and prepends it. A page that genuinely had no doctype stays without
one.

The page is read with a timeout, returned to a small pool after a reset to `about:blank`, and the
pool size is a launch option (`--browser-pages` for a clone); a clone can also ask for a visible
window (`--headful`) or attach to an existing DevTools endpoint (`--control-url`) instead of
launching. The document's URL is taken from the page after navigation
(the site may have redirected). If the URL cannot be read, the requested URL is used. A scroll pass, when
asked for, runs between settle and read with a budget of half the render timeout, clamped to 3–10
seconds; it scrolls the real scroller, stops after five no-progress ticks or 200 steps, and returns to
the top.

Closing is deterministic because a session dropped without it leaves Chromium to be killed in the
background: that prints a warning and, in a long-running process, accumulates zombie children. The
order matters — `close` **before** aborting the event driver, because the shutdown is a protocol
exchange and aborting the driver first leaves the command unanswered.

## Acceptance

| pin | means |
|---|---|
| a session's profile directory is unique per session | process id plus a monotonic stamp |
| the profile is removed when the session ends, and when launch fails | `Drop` on the profile |
| `--no-sandbox` appears only as root | the capability probe |
| an external source's extra switches are appended | the source's own flags |
| a hardened session loads an inert extension from its own temp directory, removed with the session | `stealth.md` (why `chrome.runtime` is real) |
| the launch passes its own flag list, never the driver's defaults | `disable_default_args` + `BASE_FLAGS`/`QUIET_FLAGS`; pinned by `the_launch_never_advertises_automation` |
| every read runs in an isolated world, and `Runtime` is disabled before the document runs | `stealth.md`; pinned by `browser::world::tests::nothing_in_this_crate_evaluates_in_the_main_world` |
| the settle loop needs two equal non-zero samples | a paused render is not read early |
| a zero-length document is not settled | the shell case |
| the settle budget is a ceiling | the loop's bound |
| a page is reset to `about:blank` and returned to the pool | reuse without leaking the previous DOM |
| the pool is capped and every pooled page is closed at session end | no leaked pages |
| a page that cannot be reset is dropped instead of reused | a broken page does not poison the pool |
| a redirecting page reports the final URL | read after navigation |
| a doctype is restored from its three DOM parts | `a_doctype_is_rebuilt_from_its_parts` |
| a doctype with an injected quote is dropped | `a_doctype_with_an_injected_quote_is_dropped` |
| a PDF content type is `NotHtml` | `html_content_types_are_recognised` |
| the scroll budget is bounded | `the_scroll_budget_is_bounded` |
| an ordinary fetch still allows downloads | `the_render_defaults_keep_downloads_allowed` |

**Not covered:** the live path. No capture runs a browser, and the download is unverified on this
host, so the properties above are the ones that can be read from the code and argued about; none of
them is measured against a real Chromium here.
