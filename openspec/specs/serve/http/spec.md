# serve/http Specification

## Purpose
The ten tools behind an HTTP surface, with the reference's envelopes: one handler per tool shared with the MCP transport, statuses keyed on machine codes rather than prose, request bounds that the served OpenAPI document cannot contradict, a bind gate that refuses an exposed daemon, and a router shaped as a function so the captured requests can be replayed offline.

## Requirements

### Requirement: The ten tools are served over REST, by the reference's names and routes

The system SHALL serve `POST /v1/{tool}` for `search`, `fetch`, `crawl`, `cache`, `extract`,
`find_similar`, `research`, `agent`, `diff` and `watch`, `GET /v1/tools`, `GET /openapi.json`,
`GET /v1/openapi.json` and `GET /health`.

#### Scenario: a tool call

- **WHEN** a client posts `{"old":{"markdown":"alpha\nbeta\ngamma"},"new":{"markdown":"alpha\nBETA\ngamma"}}`
  to `/v1/diff`
- **THEN** the response is 200 with the same body the reference returns for the same inputs, including
  `summary.modified_lines` and the unified rendering

#### Scenario: discovery

- **WHEN** a client gets `/v1/tools`
- **THEN** the body is ten `{name, description, endpoint}` rows in the reference's order
- **AND** `find_similar` uses the reference's underscore

### Requirement: The handler behind a route is the same handler MCP calls

The system SHALL dispatch REST routes through the same tool functions the MCP surface registers, with
the same parameter types, so the two transports cannot disagree about what a tool does.

#### Scenario: an invalid parameter

- **WHEN** either surface receives a `crawl` with `strategy: "dfs-x"`
- **THEN** both refuse it as an invalid parameter, with the same sentence

### Requirement: Every refusal carries the envelope, and its status is keyed on a code

The system SHALL answer every non-2xx with `{ok: false, error, error_reason, stage?, hint?}` and SHALL
map status from exact codes and stages, never from the prose of a message.

#### Scenario: an unknown route

- **WHEN** a client gets `/v1/nope`
- **THEN** the status is 404 with `error_reason: "not_found"` and the hint pointing at `/v1/tools`

#### Scenario: the wrong method

- **WHEN** a client gets `/v1/diff`
- **THEN** the status is 405, `Allow: POST` is present, and the body says which verb to use

#### Scenario: a failed search

- **WHEN** a `search` returns `status: "failed"`
- **THEN** the status is 502 and the body keeps `results`, `status`, `reason` and `engine_telemetry`

#### Scenario: a sentence containing "timeout"

- **WHEN** a tool-level failure's reason prose mentions a timeout but its code is not a deadline code
- **THEN** the status is not 504; only the route deadline produces 504

### Requirement: A request is bounded before it is served

The system SHALL cap a body per route (1 MiB, 5 MiB for `diff` and `extract`), refuse a body over the
cap with 413, refuse a request when the in-flight cap is reached with 429 and `Retry-After`, and
enforce the reference's parameter clamps with 400.

#### Scenario: a large upload

- **WHEN** a request body exceeds its route's cap
- **THEN** the status is 413 and the hint names `FERRET_SERVE_MAX_BODY_BYTES`

#### Scenario: a clamp

- **WHEN** `crawl` is called with `max_pages: 201`
- **THEN** the status is 400 and the hint says the field is capped at 200 in serve mode

### Requirement: The served OpenAPI document cannot promise a request the router rejects

The system SHALL build each request schema from the MCP parameter types and inject the serve-mode bounds
from the same table the router enforces.

#### Scenario: a clamp is documented

- **WHEN** a client reads `paths./v1/crawl.post.requestBody`
- **THEN** `max_pages.maximum` is 200 and `max_depth.maximum` is 5
- **AND** `search.query`'s bound is on the array branch of its union

### Requirement: A daemon refuses to start exposed

The system SHALL refuse a non-loopback bind with no token and no explicit override, naming the token
variable and the override. With a token configured, every request except `/health` SHALL require it. In
open mode, a request whose Host is not loopback SHALL be refused, and any request carrying an `Origin`
SHALL be refused.

#### Scenario: an exposed bind

- **WHEN** `ferret serve --host 0.0.0.0` runs with no token
- **THEN** it exits non-zero and prints the refusal before binding

#### Scenario: a browser reaching the daemon

- **WHEN** a request carries an `Origin` header
- **THEN** the status is 403 with `error_reason: "origin_not_allowed"`

### Requirement: A route that is not served says so

The system SHALL answer `/mcp`, `/sse` and `/compat/firecrawl` with 404, and SHALL print each one with
its reason at startup.

#### Scenario: an MCP client pointed at the daemon

- **WHEN** a client posts to `/mcp`
- **THEN** the status is 404
- **AND** the startup log says the MCP transport is stdio in this build

### Requirement: The HTTP surface is testable without a socket

The router SHALL be a function from (method, path, headers, body) to (status, headers, body), so the
captured requests can be replayed offline.

#### Scenario: the snapshot suite

- **WHEN** the suite runs
- **THEN** ten captured requests are replayed with no port bound
- **AND** the count of replayed captures is asserted
