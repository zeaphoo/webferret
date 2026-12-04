# search/engine-sessions Specification

## Purpose
The client identity an engine is queried with: a coherent TLS/HTTP2/header profile, a per-engine cookie jar, and a warm-up visit before the query — and the requirement that a degraded transport is reported rather than hidden.

## Requirements

### Requirement: Engine requests carry a coherent client identity

A request to a search engine MUST present an identity that is internally
consistent — transport fingerprint, header set and advertised user agent must
describe the same client. Mixing them is a stronger signal than any single value
being unusual.

#### Scenario: A query reaches an engine

- **WHEN** an engine adapter dispatches a query
- **THEN** the TLS profile, the HTTP/2 settings and the headers all describe one
  client profile
- **AND** the profile is the same for every request this process makes

#### Scenario: The profile changes between runs

- **WHEN** two processes ask the same engine from the same host
- **THEN** they present the same profile
- **AND** a profile is not chosen randomly per request

### Requirement: A session is per engine and survives across queries

Each engine MUST keep its own cookie jar, and MUST NOT share cookies with another
engine. A jar MUST be reused for subsequent queries within the process.

#### Scenario: Two engines in one search

- **WHEN** one search dispatches to Bing and to Wikimedia
- **THEN** each carries its own cookies
- **AND** a cookie set by one is never sent to the other

#### Scenario: A second query to the same engine

- **WHEN** the same engine is queried twice
- **THEN** the second request reuses the session established by the first
- **AND** it does not pay for a new warm-up

### Requirement: An origin is warmed before it is queried

The first request to an engine's origin MUST be a visit to a benign page rather
than the query itself, and it MUST happen at most once per engine per process.

The reference measured the difference: a fresh session per request got unrelated
results from the second query onward, while one warmed session answered 20 of 20
probe queries.

#### Scenario: First query to an engine

- **WHEN** an engine is asked for the first time in a process
- **THEN** the origin is visited before the query is dispatched
- **AND** a failure of the warm-up visit does not fail the query

#### Scenario: Later queries

- **WHEN** the same engine is asked again
- **THEN** no additional warm-up visit is made

### Requirement: A degraded transport is reported, not hidden

When the impersonating transport cannot be used, the engine MUST fall back to the
plain client and MUST report that it did.

#### Scenario: The impersonating client cannot be built

- **WHEN** the platform does not support the transport
- **THEN** queries still run over the plain client
- **AND** the response reports the degraded transport for that engine
- **AND** the fallback is not silent

#### Scenario: A request falls back after a transport failure

- **WHEN** a request through the impersonating transport fails at the transport
  layer
- **THEN** the engine's telemetry records the degraded transport
- **AND** the failure is still classified into the same closed failure vocabulary

### Requirement: Session continuity does not change the failure vocabulary

An adapter MUST keep reporting `challenge`, `rate-limit`, `timeout` and `error`
exactly as before. A new transport MUST NOT introduce a new failure class for a
caller to learn.

#### Scenario: A captcha behind the new transport

- **WHEN** the impersonating transport receives a captcha page
- **THEN** the failure is still `challenge`
- **AND** the rest window and warning code are unchanged
