# Spec Delta — fetch/tls-tier

## Purpose

The TLS-impersonation rung in the fetch ladder, and the per-domain memory that decides where a fetch
starts.

## ADDED Requirements

### Requirement: The TLS rung is opt-in

`FERRET_FETCH_TLS` SHALL accept `off` (default), `auto` and `on`. With `off`, no impersonating client
SHALL be built and a challenge SHALL escalate straight to the browser.

#### Scenario: off
- **WHEN** the tier is off and a page is fetched
- **THEN** `fetch_method` is `http`, never `tls-impersonation`

### Requirement: Blocked or unreachable HTTP retries at TLS

With the tier enabled, a challenge, shell, 403/429/503 or a connection-level failure at plain HTTP
SHALL retry through the impersonating client. A connection failure SHALL be retried at most once.

#### Scenario: a connection reset
- **WHEN** plain HTTP times out and the client exists
- **THEN** the fetch retries through TLS
- **AND** a second failure is returned rather than escalating to a browser

### Requirement: The served rung is reported

A page served through the impersonating client SHALL carry `fetch_method: tls-impersonation` and the
same extraction and completeness probe as `http`.

#### Scenario: a loopback read
- **WHEN** `FERRET_FETCH_TLS=on` serves a page
- **THEN** `fetch_method` is `tls-impersonation`

### Requirement: Routing is learned from evidence

`domain_routing` SHALL be written only when the rung that ran actually served the page: `prefer_playwright`
after the browser served a page a cheaper rung could not, `prefer_tls_impersonation` after
`FERRET_TLS_SUCCESS_THRESHOLD` such successes.

#### Scenario: a failed browser attempt
- **WHEN** a challenge escalates to the browser and the browser also fails
- **THEN** the domain is not marked

### Requirement: A stored preference changes the starting rung, and expires

A fresh `prefer_playwright` SHALL start the fetch at the browser; a fresh `prefer_tls_impersonation`
SHALL start it at the TLS rung. Both SHALL be ignored when their rung is unavailable or the row is
older than 7 days. Neither SHALL override an explicit DOM request.

#### Scenario: the browser was uninstalled
- **WHEN** a domain is marked `prefer_playwright` and no browser is installed
- **THEN** the fetch starts at HTTP instead of failing
