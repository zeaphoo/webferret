# Spec Delta — crawl/traversal

## REMOVED Requirements

### Requirement: An unimplemented strategy names itself

Removed: every documented strategy now runs.

## ADDED Requirements

### Requirement: Concurrency never overshoots the page budget

A crawl SHALL start at most `max_pages` requests, counting requests started rather than pages that
succeeded, even with more than one request in flight.

#### Scenario: A wave near the budget
- **WHEN** `max_pages` leaves room for two pages and concurrency is four
- **THEN** two requests are started, not four

### Requirement: Requests are spaced per origin

A crawl SHALL leave at least `crawl_delay_ms` between request starts to the origin, raised (never
lowered) by `robots.txt`'s `Crawl-delay`, while allowing `crawl_concurrency` requests to be in
flight.

#### Scenario: A site asks for a longer delay
- **WHEN** `robots.txt` says `Crawl-delay: 2` and the configured delay is 500 ms
- **THEN** starts are at least two seconds apart

### Requirement: A stored validator is used for revalidation

When a validator exists and `force_refresh` is false, a crawl SHALL send `If-None-Match` and/or
`If-Modified-Since`. A `304` SHALL reuse the stored page and SHALL NOT be stored as a page.

#### Scenario: A second crawl over an unchanged page
- **WHEN** the stored ETag is still current
- **THEN** the origin answers 304 and the stored markdown is reused
- **AND** the stored page is unchanged

#### Scenario: A 304 with no stored copy
- **WHEN** the origin answers 304 but the page is no longer in the cache
- **THEN** the page is read once without a validator

#### Scenario: A forced re-read
- **WHEN** `force_refresh` is true
- **THEN** no validator is sent
