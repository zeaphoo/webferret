# search/find-similar Specification

## Purpose
Finding pages that resemble another page or a concept: two retrieval legs fused by rank, the raw signal exposed rather than flattened, and an honest note about the leg this build does not have.

## Requirements

### Requirement: Similarity is served from two legs and reports which answered

A call SHALL consult the local cache and the web as configured, SHALL report how many candidates
each leg contributed, and SHALL name the strongest leg that answered: `fts5`, `search` or
`hybrid`.

#### Scenario: cache only
- **WHEN** the caller disables the web leg
- **THEN** `method` is `fts5` and `search_hits` is 0

#### Scenario: both legs
- **WHEN** both legs return candidates
- **THEN** `method` is `hybrid`

### Requirement: The relevance score is the raw fused signal

`relevance_score` SHALL be the reciprocal-rank fused score, not a value normalised against the
best result. A first-ranked candidate from one leg SHALL score `1/61`.

#### Scenario: a single top hit is not 1.0
- **WHEN** one leg returns one candidate
- **THEN** its `relevance_score` is approximately 0.0164
- **AND** `match_signals.fused_score` is the same value

#### Scenario: a page found by both legs scores higher
- **WHEN** the same URL appears in both legs
- **THEN** its score is the sum of both contributions
- **AND** it ranks above a page found by one

### Requirement: A seed page is not its own neighbour

When the caller passes a URL, that page SHALL contribute its key terms and SHALL NOT appear in
the results.

#### Scenario: the seed is excluded
- **WHEN** the seed URL is present in the cache
- **THEN** it does not appear in `results`
- **AND** the other cached pages still do

### Requirement: Each result says which leg found it

A result SHALL report `source` as `cache` or `search`, and SHALL carry `match_signals.fts5_rank`
when the cache leg found it.

#### Scenario: a cache result carries its rank
- **WHEN** a result comes from the cache leg
- **THEN** `source` is `cache`
- **AND** `match_signals.fts5_rank` is its position in that leg

#### Scenario: a web result carries no cache rank
- **WHEN** a result comes only from the web leg
- **THEN** `source` is `search`
- **AND** `match_signals.fts5_rank` is absent

### Requirement: Domain filters apply after fusion

Include and exclude domain filters SHALL be applied to every candidate, from either leg.

#### Scenario: an include filter narrows the set
- **WHEN** an include filter names one domain
- **THEN** only results on that domain are returned

### Requirement: The response says why its signal is thin

A response SHALL carry a `cold_start` advisory naming the causes it can detect, and SHALL report
`embedding_available` honestly.

#### Scenario: no embedding index
- **WHEN** the build has no embedding model
- **THEN** `embedding_available` is false
- **AND** `cold_start` opens by naming that cause

#### Scenario: a thin cache is distinguished from an odd query
- **WHEN** fewer than three cache candidates match
- **THEN** `cold_start` names the match count and the cache's size
