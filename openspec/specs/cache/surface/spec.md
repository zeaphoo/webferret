# cache/surface Specification

## Purpose
The local store as a surface: one tool with four verbs, filtered reads whose terms are AND-ed, and a change check that re-fetches and compares status as well as body.

## Requirements

### Requirement: One tool, four verbs, in the reference's precedence

A call SHALL answer at most one of `check_changes`, `stats`, `clear` or a read, in that order of
precedence, and the response SHALL carry only the keys belonging to the verb it answered.

#### Scenario: stats answers alone
- **WHEN** a caller asks for `stats`
- **THEN** the response carries `stats` and no `results`

#### Scenario: clear reports a count
- **WHEN** a caller clears with a filter that matches two rows
- **THEN** the response carries `cleared: 2`

### Requirement: A read intersects its filters and is limited

A read SHALL intersect a full-text query, a URL GLOB and a `since` bound when more than one is
given, SHALL return at most `limit` rows (default 5), and SHALL order by rank when there is a
query and by capture time otherwise.

#### Scenario: a URL pattern narrows the set
- **WHEN** a query and a URL pattern are both given
- **THEN** only rows matching both are returned

#### Scenario: the pattern matches the normalised URL
- **WHEN** a pattern names a host with `www.` that the store normalised away
- **THEN** it matches nothing, and the same pattern without `www.` matches

### Requirement: Full-text terms are AND-ed, and a query that cannot run is an error

A query SHALL search for pages containing every term. A query FTS5 cannot parse SHALL surface as
the database's own error message rather than as an empty result set.

#### Scenario: two terms mean both
- **WHEN** a caller searches two words
- **THEN** only pages containing both are returned

#### Scenario: reserved words only
- **WHEN** a caller searches `AND OR`
- **THEN** the response carries an `error` naming the syntax error
- **AND** no empty `results` array is returned

### Requirement: A budget empties bodies but never drops rows

`max_tokens_out` SHALL spend one budget across the returned bodies in order, and a row past the
budget SHALL keep its URL, title and capture time with an empty body.

#### Scenario: the second body does not fit
- **WHEN** the budget covers the first body and not the second
- **THEN** both rows are returned
- **AND** the second row's markdown is empty or truncated with a marker

### Requirement: A clear without a filter is refused

A clear SHALL require at least one filter and SHALL name the requirement when none is given.

#### Scenario: no filter
- **WHEN** a caller clears with no query, pattern or `since`
- **THEN** the response carries an error naming the three filters
- **AND** nothing is deleted

### Requirement: A change check re-fetches and compares body and status

`check_changes` SHALL re-fetch every matching page, compare the new body and HTTP status with
what is stored, report one entry per page, and continue past a page that fails.

#### Scenario: an unchanged page
- **WHEN** the re-fetched body has the same hash and the status has not moved
- **THEN** `changed` is false and no `diff_summary` is present

#### Scenario: a status flip is a change
- **WHEN** the stored status was 200 and the re-fetch returned 404 with an identical body
- **THEN** `changed` is true

#### Scenario: one failure does not silence the report
- **WHEN** one page cannot be re-fetched
- **THEN** its entry carries `error` and the other entries still carry verdicts

### Requirement: An unavailable hybrid mode is named, not silently swapped

A `hybrid` request SHALL be recognised, and because this build ships no embedding index SHALL
fall through to full-text search and say so on stderr.

#### Scenario: hybrid on a build without vectors
- **WHEN** a caller asks for `mode=hybrid`
- **THEN** the response is a full-text result set
- **AND** a warning on stderr names the missing index
