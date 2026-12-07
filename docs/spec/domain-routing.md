# Domain routing: what this install has learned about a host

`domain_routing` is the reference's table, and this build now reads and writes it. The point is
narrow: a domain that needed the browser once should not pay two failed rungs on every visit, and a
domain where the impersonating client worked should be tried there first.

## The row

| column | meaning |
|---|---|
| `prefer_playwright` | the browser served this domain where a cheaper rung did not |
| `prefer_tls_impersonation` | the impersonating client served it where plain HTTP did not |
| `http_failures` | consecutive observed blocks at the HTTP rung |
| `tls_success_count` | successful impersonations, for promotion |
| `last_updated` | when the observation was made |

`FERRET_ROUTING` (default on) controls whether the table is consulted or written. `FERRET_TLS_SUCCESS_THRESHOLD`
(default 3, the reference's `tlsSuccessThreshold`) is how many successes promote `prefer_tls`.

## What is written, and only from evidence

- HTTP serves a page → the failure streak is cleared.
- HTTP is blocked (a challenge, a shell, or 403/429/503) → the streak increments.
- The **browser actually served** a page that a lower rung could not → `prefer_playwright = 1`.
- The **impersonating client actually served** such a page → `tls_success_count += 1`, and at the
  threshold `prefer_tls = 1`.
- Nothing is marked merely because an escalation happened. A challenge that escalates and then fails
  proves the wall exists, not that a browser clears it.

## What is read

| stored | starting rung |
|---|---|
| `prefer_playwright` and a browser is installed | browser |
| `prefer_tls` and the TLS client exists | TLS |
| neither | the configured default (`FERRET_FETCH_TLS` and the ladder) |

A preference never overrides an explicit DOM request (`render_js`, `actions`, `screenshot`,
`use_auth`): the caller asked for the browser for their own reasons. A preference whose rung is no
longer available is ignored, so uninstalling the browser degrades to HTTP rather than failing every
fetch.

`mode=cache` never consults routing: a stored row is served before the ladder exists.

## Expiry

A row older than **7 days** is ignored, and the next visit starts at the cheap rung again. Without
that, one Cloudflare afternoon would pin a domain to the browser forever. The TTL is the clearing
mechanism; there is deliberately no "N successes clears it", because a domain that prefers the
browser never exercises HTTP again and so could never accumulate those successes.

## Boundaries

- **No curated domain list.** The reference ships an anti-bot allowlist that tries TLS first even
  when the tier is off. This build has no list: a domain is promoted only by observation, which keeps
  the policy auditable and avoids a list that ages badly.
- **No per-domain stealth.** `prefer_playwright` starts at the browser; whether that browser hardens
  is still `FERRET_STEALTH`'s decision (`auto` does not harden a benign visit).
- **Best effort.** A store error is logged and the ladder continues stateless; routing is an
  optimisation, never a precondition for a fetch.

## Acceptance

| pin | means |
|---|---|
| a block increments, a served page resets | `store::routing::tests::blocking_a_domain_counts_consecutively_and_success_resets` |
| the browser mark is reversible | `store::routing::tests::the_browser_mark_is_evidence_based_and_reversible` |
| TLS promotes only at the threshold | `store::routing::tests::tls_promotes_only_at_the_threshold` |
| a row older than 7 days is ignored | `store::routing::tests::a_stale_row_is_ignored` |
| a learned preference changes the starting rung, and degrades when the rung is gone | `lib::tests::a_learned_preference_changes_the_starting_rung` |
| observations are recorded from evidence | `lib::tests::routing_observations_are_recorded_from_evidence` |
