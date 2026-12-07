# Spec Delta — search/vector

## Purpose

An opt-in embedding service, a local vector table, and the three features that read them.

## ADDED Requirements

### Requirement: Embeddings are off unless configured

With no `FERRET_EMBED_API_BASE`, no embedding request SHALL be made, no vector SHALL be written, and
`find_similar` SHALL report `embedding_available: false`.

#### Scenario: the keyless install
- **WHEN** no endpoint is configured
- **THEN** `find-similar`, `cache mode=hybrid` and `context_cosine` stay keyword-only
- **AND** the payloads say which legs answered

### Requirement: A strict embedding answer

The client SHALL send at most 32 inputs per request, bound each input to 8,000 characters, and treat
a missing `data` array, a count mismatch, an out-of-range or duplicate index, a wrong width, a
non-finite value, a non-2xx status, invalid JSON or a timeout as an error.

#### Scenario: a malformed batch
- **WHEN** the service returns one vector for two inputs
- **THEN** the batch is rejected whole
- **AND** no partial vector set is stored

### Requirement: A vector is valid only for its model, endpoint and text

Every row SHALL record the provenance id (`model @ endpoint`), the width and the page's content
hash. A row whose width disagrees SHALL be skipped; a row whose hash no longer matches SHALL not be
returned as current.

#### Scenario: the page changed
- **WHEN** a page is re-fetched with a new body
- **THEN** its old vector is not used
- **AND** `ferret embed` re-embeds it

### Requirement: Backfill reports what it did

`ferret embed` SHALL embed up to `limit` pages lacking a current vector, continue past a failed page,
and report `{model, dimensions, embedded, failed, total_vectors}`.

#### Scenario: one page is refused
- **WHEN** the service rejects one page
- **THEN** the other pages are still embedded
- **AND** `failed` counts the refusal and the exit code is 1

### Requirement: The vector leg is visible

`find_similar` SHALL add a vector leg when a service is configured and the table has vectors for it,
report `source: "vector"` for hits it alone returned, and set `embedding_available` accordingly.

#### Scenario: a vector-only hit
- **WHEN** the vector leg returns a page the keyword legs missed
- **THEN** it appears with `source: "vector"`
- **AND** `method` is `hybrid` when another leg also answered

### Requirement: `cache mode=hybrid` fuses text and vectors

The full-text and vector legs SHALL be fused by reciprocal rank (`k = 60`), and the filter's query
SHALL NOT restrict the vector leg, while `url_pattern` and `since` SHALL.

#### Scenario: a vector hit with no keyword match
- **WHEN** the query's words do not occur on a page the vector leg finds
- **THEN** that page is returned with its body

### Requirement: `context_cosine` is opt-in and bounded

With `FERRET_CONTEXT_RANK=1`, search SHALL rescale `relevance_score` and `evidence_score.final` by a
multiplier in `[0.8, 1.2]` derived from query↔result cosine, set `context_cosine` to the floored
cosine, and append `ctx=<cos>` to the explanation.

#### Scenario: a failed semantic pass
- **WHEN** the embedding call fails
- **THEN** every score is unchanged
- **AND** the response carries a warning saying so
