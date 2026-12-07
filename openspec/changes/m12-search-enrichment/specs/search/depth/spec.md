# Spec Delta — search/depth

## Purpose

Four depth tiers, each with a different promise about the answer cache, engine dispatch and page
reading.

## ADDED Requirements

### Requirement: Depth decides work, and the response does not overclaim

A search SHALL accept `search_depth` with the values `ultra-fast`, `fast`, `balanced` and `deep`.
A dispatch-only tier SHALL report `fetch_time_ms: 0`, and a cache-only tier SHALL NOT dispatch an
engine.

#### Scenario: A cache-only miss

- **WHEN** `search_depth` is `ultra-fast` and the answer cache has no entry
- **THEN** the response has `status: empty`, `reason: no_results` and an empty `results`
- **AND** `engine_telemetry` is empty, because no engine was asked
- **AND** a `notice` says the cache missed and names a higher tier

#### Scenario: A cache-only hit

- **WHEN** `search_depth` is `ultra-fast` and the cache has a fresh answer
- **THEN** the response carries that answer
- **AND** every result carries `cached_at`
- **AND** no engine is dispatched

#### Scenario: A fast tier is never slowed by reading

- **WHEN** `search_depth` is `fast` and `read` is set
- **THEN** `fetch_time_ms` is `0`
- **AND** a `notice` says the tier does not read result pages

#### Scenario: A deep tier reads

- **WHEN** `search_depth` is `deep`
- **THEN** the top result pages are read, capped by `max_fetches` (default 3, maximum 20)
- **AND** `fetch_time_ms` reports the reading pass
