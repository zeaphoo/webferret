# search/engines Specification

## Purpose
What every adapter owes the pool: its own failure classified rather than thrown, one result shape across all verticals, and a declaration of which verticals it belongs to.

## Requirements

### Requirement: An engine reports its own failure and never panics

Every adapter SHALL classify a non-2xx response, a timeout, a challenge page and a
malformed body into the shared failure vocabulary, and SHALL return an empty result set
rather than an error when the origin legitimately has nothing to say.

#### Scenario: a malformed body is an engine error, not a crash
- **WHEN** an engine's payload is not the shape it expects
- **THEN** the adapter reports a transport failure for that engine
- **AND** the other engines' results are unaffected

#### Scenario: an empty answer is an empty answer
- **WHEN** an engine returns a well-formed payload with no items
- **THEN** the outcome is a successful empty set, not a failure

### Requirement: Results from every vertical share one field set

A result from a paper index, a code index or a news index SHALL be serialised with the
same fields as a web result: title and URL always, snippet and publication date when the
engine supplies them, and a rank that reflects the engine's own ordering.

#### Scenario: a paper result carries the same fields as a web result
- **WHEN** a `papers` search returns an arXiv entry
- **THEN** the result has the same keys as a Bing result, differing only in which
  optional fields are present

### Requirement: An engine declares the verticals it belongs to

An engine SHALL be dispatched only for the verticals whose pool names it, so that a
`docs` query does not pay for a paper index.

#### Scenario: an engine outside the vertical is not dispatched
- **WHEN** a query routes to `docs`
- **THEN** no `papers`-only engine appears in the telemetry
