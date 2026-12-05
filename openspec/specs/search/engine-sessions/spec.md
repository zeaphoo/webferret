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

### Requirement: The engine query carries the origin's on-topic shape

A request to a search engine SHALL use the query string the capability was measured
with, not a minimal `?q=` form. For Bing that is `q`, `setlang=en` and `form=QBRE`,
with `cc` added only for a country other than the United States.

Dropping `setlang` is not a cosmetic difference: the origin then determines the
market from its own cookies and the caller's IP, and answers with pages localised to
that market rather than to the query.

#### Scenario: the language parameter is present
- **WHEN** the Bing adapter builds a request for any query
- **THEN** the URL contains `setlang=en` and `form=QBRE`
- **AND** an absent country adds no `cc`, while `us` adds none either

#### Scenario: a market-localised answer is not mistaken for a search result
- **WHEN** the origin answers with a page that parses into results that share nothing
  with the query
- **THEN** the engine does not present them as an answer

### Requirement: Transport preparation is not charged to the query budget

Making an engine's transport ready — the session's warm-up visits — SHALL happen
before a query's latency budget starts, once per engine per process.

A warm-up that runs inside the query's budget makes the first search of a process pay
for preparation the later searches do not, and under a soft pool deadline it is
abandoned mid-flight and reported as an engine failure with no results.

#### Scenario: the first search of a process is not slower in outcome than the second
- **WHEN** a search runs in a fresh process
- **THEN** the engines' warm-up visits complete before the query clock starts
- **AND** the outcome is not `timed out` merely because preparation ran

#### Scenario: preparation happens once
- **WHEN** two searches run in one process
- **THEN** each engine's warm-up is performed during the first only

### Requirement: A decoy answer is retried once

When an engine parses a response and none of the results are about the query, the
engine SHALL make one further attempt on the same session before reporting what it
parsed. The retry SHALL be bounded so that a persistently blocked engine is not
re-requested indefinitely.

An engine can answer with a page titled by the query that holds ten results about
something else, and this is not a challenge: it needs a second request, not a browser.

#### Scenario: a decoy is asked again
- **WHEN** every parsed result fails the off-query test
- **THEN** the engine issues at most one more request
- **AND** reports the results of the better attempt

#### Scenario: a weak tail is not a decoy
- **WHEN** at least one result is about the query
- **THEN** no retry happens

#### Scenario: an empty answer is not a decoy
- **WHEN** the response parses into no results at all
- **THEN** the retry still happens at most once, and the empty answer is reported as
  an empty answer
