# Design — TLS rung and domain routing

## One identity, two lanes

`ferret-tls` already builds a `wreq` client with a pinned profile, platform and cookie jar. The fetch
tier builds one more session from the same spec builder, with `engine: "fetch"`, no warm-up URL and
the fetch timeouts. Reusing the crate keeps the two lanes presenting the same browser identity — the
condition for a clearance cookie to be reusable across them.

## Why `off` is the default

The reference defaults `WIGOLO_TLS_TIER` to `off`, and the reason holds: an impersonating client is a
heavier dependency and a pinned identity, not a strictly better HTTP. `auto` is the useful middle
(blocked → retry with a different handshake), and `on` is for a caller who knows the origin.

## Why a connection failure retries once

A plain client that times out has not learned anything about the page — some origins close the
connection before a response exists, so the status-based escalation never fires. One retry bounds the
cost, and a second failure is returned rather than escalating to a browser that would also time out.

## Evidence, not escalation

The reference marks `prefer_playwright` as an escalation happens. This build waits until the browser
**served** the page. A challenge that escalates and then fails tells us the wall exists; it says
nothing about whether a browser clears it, and marking on escalation would pin a domain to a rung
that did not work.

## Expiry instead of a success counter

`prefer_playwright` means HTTP is skipped, so the success counter that could clear it is never
exercised. A 7-day TTL is the clearing mechanism: it bounds how long one bad afternoon can shape
routing, and it needs no background job.

## Divergence

- No curated TLS domain list (see above).
- No `browserFallbackThreshold`-based marking on generic failures: the browser success is the
  evidence, and a threshold without evidence would be a guess.
- TTL-based expiry is this build's; the reference clears only for a curated SPA list, which this build
  does not have.
