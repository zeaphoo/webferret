# The TLS-impersonation tier

A second HTTP client whose TLS and HTTP/2 handshake look like a desktop Chrome's. It exists because
some origins refuse or reset a plain client before any page is read, and a browser launch is a much
larger hammer than a different handshake.

`ferret-tls` already presented this identity for the search-engine lane. This change wires that
client into the **fetch ladder**, as `Tier::Tls`, with the reporting the wire contract already
reserved for it (`fetch_method: tls-impersonation`).

## Modes

| `FERRET_FETCH_TLS` | behaviour |
|---|---|
| `off` (default) | the rung does not exist; a challenge escalates straight to the browser |
| `auto` | plain HTTP first; the impersonating client is tried when the HTTP rung is blocked or fails at the connection level |
| `on` | every page read starts at the impersonating client |

The default is `off`, matching the reference (`WIGOLO_TLS_TIER`), and for the same reason: a pinned
identity is a heavier client, not a strictly better one. A domain promoted by routing (below) starts
at this rung even in `auto`.

`FERRET_FETCH_TLS_PROFILE` and `FERRET_FETCH_TLS_PLATFORM` select the profile and claimed platform
from the same closed set the engine lane uses. An unknown value logs a warning and falls back to the
built-in pin / the host platform, rather than failing every fetch.

## When it runs

```
HTTP ──challenge/shell/4xx──▶ TLS ──still blocked──▶ browser
  │
  └──connection timeout/reset──▶ TLS ──failure──▶ report
```

- **Escalation from a signal** is the ladder's existing rule: a challenge, a shell, or an error
  status climbs one rung. With the tier enabled, the rung above plain HTTP is now the impersonating
  client instead of the browser.
- **Escalation from a connection failure** is new: a timeout or transport error at plain HTTP has
  not judged the page — an origin that resets a plain client can answer this one. One retry, only
  when the client exists; if it also fails, that failure is returned (a browser would also time
  out, and asking for one would double the latency).
- A **304** is honoured through this client too: conditional headers are sent, and a not-modified
  answer keeps `not_modified` semantics.

## What it reports

`fetch_method: tls-impersonation`, the same extraction and the same `content_completeness` probe as
the plain HTTP rung: the transport changed, the page did not.

## Boundaries

- **Not a browser.** No JavaScript, no cookies from a page, no DOM. A page whose content is rendered
  client-side still needs the browser rung.
- **Not a stealth browser.** The impersonated profile is a handshake identity; `mode=stealth` is the
  browser-side equivalent (`stealth.md`) and they are independent knobs.
- **Pinned, not randomized.** One host presenting a different browser on every request is a louder
  signal than one uncommon browser, so a profile stays fixed for the install.
- **A client that fails to build** disables the rung with a warning and falls back to plain HTTP; an
  opt-in client must never turn into an outage.

## Acceptance

| pin | means |
|---|---|
| `off` never builds a client; `auto`/`on` do | `lib::tests::the_tls_rung_exists_only_when_the_tier_is_enabled` |
| `on` starts at TLS; `auto` at HTTP; a DOM request at the browser | `lib::tests::the_tls_tier_changes_the_starting_rung` |
| a loopback read through the rung reports `tls-impersonation` | `tests/fetch_tls.rs::mode_on_serves_through_the_impersonating_client` |
| with the tier off the same origin is served by `http` | `tests/fetch_tls.rs::mode_off_serves_through_plain_http` |
