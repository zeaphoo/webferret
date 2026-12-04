# core/storage Specification

## Purpose
The cache directory as a shared artifact — the reference's schema applied unchanged, its migration bookkeeping, its URL keys and its zone-less UTC timestamps, so either implementation can read the other's file.

## Requirements

### Requirement: The storage directory is interchangeable with the reference's

A cache directory written by this implementation SHALL be readable by the reference
implementation and the reverse. The schema SHALL be the reference's, applied from
`crates/ferret-core/migrations/` without modification, and those tables SHALL NOT be
extended with columns, indexes or triggers of this project's own.

#### Scenario: the schema is not ours to change
- **WHEN** a migration or column is needed that the reference does not have
- **THEN** it goes in a new migration with a new number
- **AND** the existing tables keep their shape

#### Scenario: migration bookkeeping is the reference's table
- **WHEN** a migration is applied
- **THEN** it is recorded in `schema_migrations(name TEXT PRIMARY KEY, applied_at
  INTEGER NOT NULL)` with millisecond units
- **AND** a directory already containing rows in that table is not re-migrated

#### Scenario: a fresh directory is created and migrated
- **WHEN** the store is opened against a path with no database
- **THEN** the base schema and every migration that does not require the vector
  extension are applied
- **AND** each applied migration is recorded by name in `schema_migrations`

#### Scenario: reopening applies nothing
- **WHEN** the store is opened a second time
- **THEN** no migration runs again
- **AND** existing rows are unchanged

### Requirement: A cache key normalises a URL the reference's way

Two URLs that differ only in a way a person would call the same page SHALL map to one
cache row: case of scheme and host, a leading `www.`, tracking parameters, the order of
query parameters, and a trailing slash.

#### Scenario: equivalent spellings are one row
- **WHEN** `https://WWW.Example.com:443/Path/?utm_source=x&b=2&a=1` and
  `https://example.com/Path?a=1&b=2` are cached in either order
- **THEN** one row exists and a read by either spelling returns it

#### Scenario: different pages stay different rows
- **WHEN** two URLs differ in path, in a non-tracking parameter, or in a parameter
  value
- **THEN** they are separate rows

### Requirement: Timestamps are zone-less UTC, written and read consistently

Timestamps written to the database SHALL use `YYYY-MM-DD HH:MM:SS` in UTC, matching
what the reference writes and what SQLite's `datetime('now')` produces. A timestamp read
back SHALL be interpreted as UTC, not as local time.

#### Scenario: expiry does not shift with the host's timezone
- **WHEN** a row is written with an expiry one hour in the future and read back
- **THEN** it is not expired
- **AND** the same is true with the process's timezone set to a large offset

### Requirement: A machine failure is never stored as a settled read

Only a successful read SHALL be written to the cache. A failure that means "this host
could not do it" — no browser installed, the TLS rung unbuilt — SHALL NOT be cached,
and SHALL NOT later be served as if the page had been read.

#### Scenario: a missing component is not cached
- **WHEN** a fetch fails because the browser is not installed
- **THEN** no cache row is written
- **AND** a later fetch with a browser installed performs a real read

#### Scenario: a successful read is cached
- **WHEN** a fetch succeeds
- **THEN** the row records the URL, the normalized URL, the markdown, the fetch method,
  the content hash, the fetch time and the expiry
