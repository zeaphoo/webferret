# search/cache Specification

## Purpose
A repeated query answered from storage instead of the engines — what is stored, what the key ignores, and why the replay recomputes its status rather than restoring it.

## Requirements

### Requirement: A repeated query is answered from storage

A search SHALL consult the stored answer set before dispatching any engine, unless the
caller asks for a fresh run. Results served from storage SHALL be marked as cached and
carry the time the answer was captured.

#### Scenario: the second run of a query does not dispatch engines
- **WHEN** the same query is run twice with caching enabled
- **THEN** the second run reports every result as cached, with its capture time
- **AND** no engine request is made

#### Scenario: case and surrounding space do not defeat the cache
- **WHEN** a query is repeated with different letter case or padding
- **THEN** it resolves to the same stored answer
- **AND** the stored query text is the one that was asked first

#### Scenario: a caller can force a fresh run
- **WHEN** a caller asks for a fresh run
- **THEN** storage is not consulted
- **AND** the fresh answer replaces the stored one

### Requirement: A cached answer keeps its reported status

A served answer SHALL report the status and reason it had when it was captured, so that
a run which was degraded when it was made does not become a success when it is replayed.

#### Scenario: a degraded answer stays degraded
- **WHEN** an answer was captured with a non-`ok` status
- **THEN** replaying it reports the same status and reason
