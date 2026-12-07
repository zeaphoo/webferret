# Design — browser interaction

## Where actions run

```
launch → navigate → settle → (scroll) → actions → 2 s re-settle → screenshot → read
```

Actions must run **after** the settle wait (a selector does not exist before the DOM does) and
**before** the body is read (the body must be the one the caller produced). The re-settle is bounded
at 2 s rather than reusing the full budget: a click can replace the document, but an interactive
fetch should not pay a second full settle for a page that is already done.

## A failed action is data

The reference records per-action failures and continues; so does this build. The two arguments:

- the page may still be worth returning, and discarding it turns a moved selector into a failed
  fetch;
- the failure belongs to one step, and `action_results[i].error` says which.

What is *not* tolerated is an unknown action **type**: that is a request error caught at parse time,
because it is a typo in the caller's script, not a property of the page.

## Full-page capture

CDP has no `fullPage` flag. The scrollable size comes from `Page.getLayoutMetrics`
(`cssContentSize`) and becomes the screenshot clip with `captureBeyondViewport`. A page too large for
the compositor fails with the browser's own error rather than being silently cropped to the viewport:
a caller who asked for the page and received 720 pixels would have no way to know.

## Why no profile copy

Playwright's `storageState` is a small JSON file; a Chrome profile is hundreds of megabytes of
cookies, history and unrelated credentials. Copying it is a data-handling decision, and the same
capability is available with a smaller blast radius by attaching to a Chrome the human started
(`FERRET_CDP_URL`). So: a state file, or an attach, and no third path.

## Cookies before local storage

Cookies decide whether the request is authenticated at all, so a cookie failure is fatal
(`auth_unavailable`). A local-storage item a browser refuses degrades app state, not the session, so
it is logged and skipped. Treating the two the same would either discard a usable session over one
key, or hand the caller an anonymous request it believes is authenticated.

## Why an authenticated read is never cached

The cache is shared by every later caller of the same URL. A logged-in view is one caller's page, and
writing it into that shared row would serve their private render to the next process. The cost — a
repeat `use_auth` fetch dials again — is the correct trade.

## Divergence

The reference also routes `use_auth` through a Chrome profile copy and a Playwright context. This
build has neither; the state file and the CDP attach cover the same two cases with fewer moving
parts. The wire fields (`actions`, `action_results`, `screenshot`, `use_auth`) are the reference's.
