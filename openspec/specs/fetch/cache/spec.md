# fetch/cache Specification

## Purpose
The rung in front of the ladder: when a stored page may be served, what it reports about itself, and the two ways it must not be used (a forced read, a shell capture).

## Requirements

### Requirement: The cache rung is consulted before the network

A fetch SHALL consult the cache before entering the HTTP tier, unless the caller asks
for a fresh read. A served row SHALL report `fetch_method: "cache"` and the time it was
captured, and SHALL NOT be reported as an HTTP read.

#### Scenario: the second fetch of a URL is served from the cache
- **WHEN** the same URL is fetched twice with caching enabled
- **THEN** the second response reports `fetch_method: "cache"`
- **AND** carries the first read's capture time
- **AND** completes without a network request

#### Scenario: a caller can force a fresh read
- **WHEN** a caller asks for a fresh read
- **THEN** the cache is not consulted
- **AND** the response reports the transport that actually served it
- **AND** the fresh read replaces the cached row

#### Scenario: a stale row is a miss
- **WHEN** a cached row is past its expiry
- **THEN** the fetch goes to the network
- **AND** the response does not claim to be cached

#### Scenario: caching can be turned off
- **WHEN** caching is disabled in the configuration
- **THEN** no row is read and no row is written
