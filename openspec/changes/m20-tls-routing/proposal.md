# Proposal — m20: the TLS rung and per-domain routing

## Why

`Tier::Tls` was declared and always unavailable: `ferret-tls` presented a browser-shaped handshake
for the search-engine lane, and the fetch ladder had no way to use it. `domain_routing` was in the
schema with `prefer_playwright` / `prefer_tls_impersonation` columns and nothing read or wrote them.

Two consequences: an origin that blocks or resets a plain client needed a full browser launch, and a
domain that had already proved it needed one paid for two failed rungs on every visit.

## What Changes

- `FERRET_FETCH_TLS=off|auto|on` (default `off`): the impersonating client joins the ladder.
  - `auto`: tried when plain HTTP is blocked (challenge/shell/403/429/503) or fails at the connection
    level; a connection failure gets exactly one retry.
  - `on`: every page read starts there.
- `FERRET_FETCH_TLS_PROFILE` / `FERRET_FETCH_TLS_PLATFORM` select the pinned identity.
- `FERRET_ROUTING` (default on) reads and writes `domain_routing`:
  - the browser mark is set only after the browser *served* a page a cheaper rung could not;
  - TLS promotion after `FERRET_TLS_SUCCESS_THRESHOLD` successes (default 3);
  - a row older than 7 days is ignored, so one blocked day does not pin a domain forever;
  - a learned preference starts at that rung and is ignored when the rung is unavailable.
- `fetch_method: tls-impersonation` is now produced by this build, not only accepted.

## What is NOT covered

- **A curated anti-bot domain list.** The reference ships one that opts domains into TLS-first even
  with the tier off; this build promotes by observation only.
- **TLS for the browser's subresources.** The rung is a page client, not a browser transport.
- **Clearing a preference on success.** A browser-preferred domain never exercises HTTP again, so the
  7-day TTL is the clearing mechanism instead.

## Accountability

- **Snapshot regression**: unchanged; no wire field is added (`tls-impersonation` already existed).
- **Tests**: the mode matrix and starting rung, the routing table's evidence rules and TTL, a
  loopback read through the impersonating client, and a loopback read that stays on HTTP when the
  tier is off.
- **Docs**: `tls-tier.md`, `domain-routing.md`, protocol/README notes.
