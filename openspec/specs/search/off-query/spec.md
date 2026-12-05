# search/off-query Specification

## Purpose
Whether an engine answered the question that was asked — decided for the answer as a whole rather than per result, with the text matching that makes the judgement usable on real pages.

## Requirements

### Requirement: An engine's answer is judged as a set

An engine whose results are dominated by pages unrelated to the query SHALL have its whole
result set dropped and reported as `off_query`, and an engine whose set is about the query
SHALL keep it — including results that individually share little with the query text.

A set of fewer than three results SHALL NOT be judged: one result is not evidence of what
the engine thought was asked.

#### Scenario: a coherent set survives despite weak individual results
- **WHEN** an engine returns ten results of which two carry the query's words and the first
  three include one of them
- **THEN** all ten are kept

#### Scenario: an incoherent set is dropped whole
- **WHEN** an engine returns ten results of which one carries the query's words and none of
  the first three does
- **THEN** none are kept
- **AND** the engine's outcome is `off_query` with the number of dropped results in its
  message

#### Scenario: a set too small to judge is kept
- **WHEN** an engine returns two results about something else entirely
- **THEN** they are kept, because a two-result set cannot be shown to be incoherent

### Requirement: Matching accounts for how people and engines write

The set test SHALL treat text the way the reference does: folding case and diacritics,
ignoring stopwords in several languages, matching unspaced scripts on character bigrams,
expanding short numeronyms, tolerating one inserted, deleted or transposed letter, joining
hyphenated compounds, and reading the URL as part of the text.

#### Scenario: a typo the engine silently corrected still counts as a match
- **WHEN** the query says `javascirpt` and a result says `javascript`
- **THEN** the result counts as touching the query

#### Scenario: a substituted letter does not count
- **WHEN** the query says `react` and a result says `reach`
- **THEN** the result does not touch the query on that word alone

#### Scenario: a numeronym matches its expansion
- **WHEN** the query says `k8s` and a result says `kubernetes`
- **THEN** the result counts as touching the query

#### Scenario: the URL is searchable text
- **WHEN** the query's word appears only in a result's URL
- **THEN** the result counts as touching the query

### Requirement: A query in a script the results never use is not evidence against them

A query token written in a script that appears nowhere in an engine's titles and snippets
SHALL NOT count against that set, because cross-language results are expected. A query
written only in a non-Latin script whose results show none of it SHALL count as an engine
answering in the wrong language.

#### Scenario: a Latin query is not failed by Chinese results
- **WHEN** a query contains Latin words and the results are in Chinese
- **THEN** the Latin words are judged only on what the set can show

#### Scenario: a wholly non-Latin query with wholly Latin results is incoherent
- **WHEN** every query token is non-Latin and no result shows any of those scripts
- **THEN** the set is dropped

### Requirement: Dropping a set is reported as such

When a set is dropped, the engine's telemetry outcome SHALL be `error` with a message that
begins `off_query` and states how many results were dropped, and the pool's reasons SHALL
include `off_query`.

#### Scenario: the label reaches the payload
- **WHEN** every engine's set is dropped as off-query and no results remain
- **THEN** the reported status is `failed` and the reason is `off_query`

#### Scenario: a dropped set is not a partial answer
- **WHEN** one engine's set is dropped and another engine answered
- **THEN** the surviving results are returned
- **AND** the dropped engine is reported as an error, not as an engine that answered nothing
