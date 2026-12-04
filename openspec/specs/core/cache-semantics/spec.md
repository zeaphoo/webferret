# core/cache-semantics Specification

## Purpose
What may be stored, under which key, and when a read is settled — so that a cache directory is interchangeable with the reference's and a machine failure is never cached as an answer.

## Requirements

### Requirement: The cache directory is interchangeable between implementations

A cache written by one implementation MUST be readable by the other. Table names,
column names and the on-disk file name MUST match the reference exactly, so a
user can switch binaries without a migration step.

#### Scenario: Reading a cache written by the other implementation

- **WHEN** the Rust implementation opens a data directory populated by the
  reference implementation
- **THEN** it reads existing search results and page bodies without a migration
- **AND** it does not drop or rewrite tables it did not create

#### Scenario: Writing a cache for the other implementation

- **WHEN** the Rust implementation stores a search result
- **THEN** the row is readable by the reference implementation using the same
  queries the reference already issues

### Requirement: A search cache key covers every input that changes the answer

Two calls with the same query but different filters MUST NOT share a cache entry.
The key MUST incorporate every parameter that can change the result set.

#### Scenario: Domain filter changes the key

- **WHEN** two calls use the same query but one sets `include_domains`
- **THEN** they produce different cache keys
- **AND** the second call does not return the first call's unfiltered results

#### Scenario: Depth changes the key

- **WHEN** two calls use the same query but different `search_depth`
- **THEN** they produce different cache keys
- **AND** a shallow entry is not served to a deeper request that promises page
  text

#### Scenario: Cached payload is re-filtered on read

- **WHEN** a cached entry is served
- **THEN** the caller's domain filters are applied to the cached results again
- **AND** a filter that the key did not include can still not leak through

### Requirement: Only settled reads may be cached

A cache entry that answers a request for page text MUST distinguish a page that
finished loading from a page that was never successfully read. Treating the
second as the first makes a transient failure permanent.

#### Scenario: Page timed out

- **WHEN** a page fetch times out during a search
- **THEN** the failure is recorded on the result for that response
- **AND** the read is not treated as settled for later cache hits
- **AND** a later call that asks for page text fetches the page again

#### Scenario: Browser engine unavailable

- **WHEN** the page could not be read because no browser engine is installed
- **THEN** the failure is classified as a machine failure
- **AND** the read is not treated as settled
- **AND** the cached failure does not outlive installing the engine

#### Scenario: Page loaded but contained no text

- **WHEN** a page fetched successfully and the extractor found no body text
- **THEN** the empty body is cached as a settled read
- **AND** a later call does not re-fetch to look for text that was never there

#### Scenario: Body dropped by the character budget

- **WHEN** a page loaded but its body was truncated away by the response budget
- **THEN** the read counts as settled, because the page itself was read
- **AND** the stored body remains available to a later call with a larger budget

#### Scenario: Transient failure is not a property of the page

- **WHEN** a failure is attributable to the caller's deadline or to the host's
  missing components
- **THEN** it does not settle the read
- **AND** only a failure attributable to the page itself may be cached as final

### Requirement: Stale entries are labelled, never silently served

A response built from a cache entry MUST say so, and MUST NOT claim freshness it
does not have.

#### Scenario: Serving a fresh entry

- **WHEN** a cached search entry is within its freshness window
- **THEN** each result is marked as cached and carries the time it was captured
- **AND** the response does not re-run the engines

#### Scenario: Serving an entry past its window

- **WHEN** a cached entry is older than the configured window and the caller did
  not force a refresh
- **THEN** the response indicates staleness
- **AND** the caller can distinguish it from a fresh result

#### Scenario: Cache-only depth on a miss

- **WHEN** `search_depth` is cache-only and no entry exists
- **THEN** the response is empty and succeeds
- **AND** it carries a notice naming the retry that would search the network
- **AND** it does not silently upgrade itself to a network call

### Requirement: Forced refresh bypasses every cache layer

A caller that explicitly asks for fresh data MUST NOT receive cached bytes from
any layer.

#### Scenario: Force refresh on search

- **WHEN** a search is issued with a forced refresh
- **THEN** no cached search entry is used
- **AND** no cached page body is reused for the enrichment step

#### Scenario: Conditional revalidation

- **WHEN** a page is re-fetched and the origin answers with a not-modified status
- **THEN** the stored body is reused
- **AND** the response reports a successful read rather than an empty page

### Requirement: The engine health ledger survives the process

An engine that a request learned is rate-limited MUST stay rested for the next
process, including a different binary sharing the same data directory.

#### Scenario: An engine is rate-limited in one process

- **WHEN** an engine returns a rate-limit response and is put to rest
- **THEN** the rest is persisted with its remaining duration
- **AND** a subsequent process skips that engine instead of retrying it

#### Scenario: Two processes update the same engine

- **WHEN** two processes record health for the same engine at once
- **THEN** neither update is lost
- **AND** a corrupted or unreadable record does not prevent a search from running
