# search/fanout Specification

## Purpose
One call, several dispatches: a query list hedged at once and fused, the bounded variants a single query can be asked in, and the aggregation that makes many dispatches look like one answer.

## Requirements

### Requirement: A search accepts one query or a list of them

The `query` input SHALL accept a single string or an array of strings. An array SHALL be
normalised by trimming each entry, dropping empty entries, and removing duplicates by a
case- and whitespace-insensitive key while keeping the spelling that appeared first.

#### Scenario: the response echoes a list as one display string
- **WHEN** a caller sends two queries
- **THEN** the response's `query` is the two joined by ` | `
- **AND** `queries_executed` lists them separately

#### Scenario: duplicates collapse to one
- **WHEN** a caller sends `["Rust async", "rust  async", "rust async"]`
- **THEN** one query is dispatched, spelled as it appeared first

#### Scenario: an empty list is an input error
- **WHEN** every entry of the list is empty or whitespace
- **THEN** the call fails with an input error rather than dispatching nothing

### Requirement: Every selected engine is asked every query, and the answers are fused

A multi-query call SHALL dispatch each selected engine for each query, and SHALL fuse the
per-query ranked lists by reciprocal rank into one result list with `relevance_score`
normalised against the best observed score.

#### Scenario: results from different queries are merged by URL
- **WHEN** two queries return a result with the same URL
- **THEN** the fused list contains that URL once
- **AND** it ranks at least as high as it did in the better of the two lists

### Requirement: Per-engine telemetry is aggregated across dispatches

When an engine is dispatched more than once for one call, its telemetry row SHALL sum the
latencies and result counts across dispatches, report `error` if any dispatch errored, and
count `dedup_kept` against the final fused set.

`engines_used` SHALL list only engines that contributed at least one result to the final
fused list — not every engine that was dispatched.

#### Scenario: an engine that answered but contributed nothing is not used
- **WHEN** an engine's only result is deduplicated away by another query's copy
- **THEN** it does not appear in `engines_used`
- **AND** its telemetry row still records the dispatch

#### Scenario: one erroring dispatch marks the engine as errored
- **WHEN** an engine succeeds for one query and errors for another
- **THEN** its aggregated outcome is `error`

### Requirement: A single query may be dispatched more than once, within a bound

For a single-query call, at most two additional dispatches SHALL fire concurrently: one for
a bare atomic code token when the query carries one, and one quoted variant for each
compound token. An array call SHALL NOT add variants, because the caller supplied them.

A variant SHALL be reported in `query_understanding.rewrites`, and SHALL be skipped when it
equals the original after trimming and case folding, or when no engine was reached for it.

#### Scenario: an error token is dispatched on its own
- **WHEN** the query contains `ERR_MODULE_NOT_FOUND`
- **THEN** a dispatch for the bare token fires
- **AND** it is reported in `rewrites`

#### Scenario: a compound token is quoted
- **WHEN** the query contains `sqlite-vec`, `rrf_k` or `fts5`
- **THEN** a dispatch with that token quoted fires
- **AND** an ordinary word is never quoted this way

#### Scenario: an array call gets no variants
- **WHEN** a caller sends two queries, one of which carries an error token
- **THEN** only the two supplied queries are dispatched
