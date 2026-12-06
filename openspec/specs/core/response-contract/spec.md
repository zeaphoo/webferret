# core/response-contract Specification

## Purpose
The wire contract itself: the envelope, the fields that are conditional and must be absent rather than null, the closed value sets, and the two failure projections the reference emits.

## Requirements

### Requirement: Uniform success shape per tool

Every tool MUST return a JSON object whose top-level fields match the captured
inventory in `contracts/fields.md` for that tool. Fields observed at 100%
presence MUST always be present. Fields observed below 100% presence MUST be
present exactly when the captured triggering condition holds, and MUST be absent
otherwise — not `null`, absent.

#### Scenario: Search with results

- **WHEN** `search` returns at least one result
- **THEN** the payload contains `status`, `results`, `query`, `engines_used`,
  `total_time_ms`, `response_time_ms`, `search_time_ms`, `fetch_time_ms`,
  `query_understanding`, `queries_executed`, `engine_telemetry`,
  `engine_warnings`, and `engine_pool`
- **AND** `status` is `ok` or `partial`

#### Scenario: Search that reached no engine

- **WHEN** every dispatched engine failed
- **THEN** `status` is `failed` and `reason` is `all_engines_failed`
- **AND** `results` is an empty array, not absent, not `null`

#### Scenario: Fetch of a readable page

- **WHEN** `fetch` returns content
- **THEN** the payload contains `url`, `title`, `markdown`, `metadata`, `links`,
  `images`, `cached`, and `fetch_method`
- **AND** `fetch_method` names the tier that served the bytes

#### Scenario: Result enriched with a cross-encoder score

- **WHEN** a `search` result was reranked
- **THEN** `evidence_score.components.cross_encoder` is present
- **AND** when the result was not reranked the field is absent

### Requirement: Closed value sets are enumerated

Every field listed in `contracts/enums.md` MUST accept only the values observed
there. A value outside that set is a contract violation, not an extension point:
adding one requires a spec delta.

#### Scenario: Search status is a closed set

- **WHEN** any `search` response is produced
- **THEN** `status` is one of `ok`, `partial`, `empty`, `failed`
- **AND** `reason`, when present, is one of `some_engines_failed`, `off_query`,
  `all_engines_failed`, or `no_results`

#### Scenario: Fetch method is a closed set

- **WHEN** any successful `fetch` response is produced
- **THEN** `fetch_method` is one of `cache`, `http`, `tls-impersonation`,
  `browser`, or `reddit-api`

### Requirement: Failure shapes differ between the CLI and MCP surfaces

A failure MUST NOT be assumed to have one shape. The CLI and the MCP transport
report the same underlying failure differently, and both shapes are contract.

The CLI returns the tool's own output object with an `error` string carrying a
human-readable message. The MCP transport discards that object and returns a
stage envelope instead, where `error` is a machine code, `error_reason` carries
the message, and `stage` names the phase that failed.

#### Scenario: Fetch fails over the CLI

- **WHEN** `webferret fetch <url> --json` cannot read a page
- **THEN** the payload is the normal fetch shape with empty `title`, `markdown`,
  `links` and `images`
- **AND** `error` holds a prose message such as `Upstream returned HTTP 404`
- **AND** `http_status` is present when the upstream returned a status
- **AND** there is no `ok` field and no `stage` field

#### Scenario: Fetch fails over MCP

- **WHEN** the `fetch` tool cannot read a page
- **THEN** the tool result is the stage envelope
  `{ error, error_reason, stage, hint? }` and the result is flagged as an error
- **AND** `error` is a stable machine code, not prose
- **AND** `stage` is one of `fetch`, `search`, `crawl`, `cache`, `extract`,
  `find_similar`, `research`, `agent`, `diff`, or `watch`

#### Scenario: Search degrades over MCP

- **WHEN** a `search` call succeeds with some engines failed
- **THEN** the tool result is the search payload, not a stage envelope
- **AND** the `warning` field is replaced by `notice`, merging with any existing
  `notice` if one is present

### Requirement: Evidence carries byte-exact provenance

Every evidence item MUST locate its excerpt in the source, so a caller can verify
it without re-fetching.

#### Scenario: Evidence excerpt is pinned to the source

- **WHEN** a result is enriched with evidence
- **THEN** each evidence item carries `source_span.start` and `source_span.end`,
  both integers measured in the source text
- **AND** carries a `citation_id` of exactly 12 hexadecimal characters
- **AND** `start` is less than or equal to `end`

#### Scenario: Citations reference evidence by id

- **WHEN** a response carries both `citations` and `evidence`
- **THEN** each `citations[].citation_id`, when present, matches a
  `evidence[].citation_id` in the same response

### Requirement: Machine failures and page failures are distinguishable

A failure caused by the hosting machine MUST NOT be reported with the same code
as a failure caused by the target page. A caller retrying a page failure is
making a different decision from a caller retrying after installing a component.

#### Scenario: No browser engine on the host

- **WHEN** the browser tier cannot launch because no engine is installed
- **THEN** the failure carries the browser-unavailable machine code
- **AND** the payload does not describe the target page as broken

#### Scenario: Anti-bot challenge not cleared

- **WHEN** every tier is exhausted on a challenge-protected page
- **THEN** the failure carries the blocked-by-challenge code
- **AND** `challenge_class` records the classified challenge type
- **AND** no page body is returned as content

#### Scenario: Upstream returns an error status

- **WHEN** the origin returns 404, 419 or 429
- **THEN** `http_status` records the status
- **AND** the failure is classified as a page failure, not a machine failure

### Requirement: The payload has exactly three projections

One underlying payload MUST be renderable three ways, and each projection is
contract on its own surface.

#### Scenario: Streaming answer projection

- **WHEN** `search` is called with `format=stream_answer`
- **THEN** the payload is reshaped so the synthesized answer appears under
  `stream`
- **AND** every other field of the search payload is preserved alongside it

#### Scenario: Synthesis requested without a provider

- **WHEN** `format=answer` is requested and no LLM provider is configured
- **THEN** the call still succeeds
- **AND** the evidence payload is returned for the caller to assemble
- **AND** the reason is surfaced as a notice, not as a failure
