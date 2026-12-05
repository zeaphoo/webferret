## ADDED Requirements

### Requirement: The engine query carries the origin's on-topic shape

A request to a search engine SHALL use the query string the capability was measured
with, not a minimal `?q=` form. For Bing that is `q`, `setlang=en` and `form=QBRE`,
with `cc` added only for a country other than the United States.

Dropping `setlang` is not a cosmetic difference: the origin then determines the
market from its own cookies and the caller's IP, and answers with pages localised to
that market rather than to the query.

#### Scenario: the language parameter is present
- **WHEN** the Bing adapter builds a request for any query
- **THEN** the URL contains `setlang=en` and `form=QBRE`
- **AND** an absent country adds no `cc`, while `us` adds none either

#### Scenario: a market-localised answer is not mistaken for a search result
- **WHEN** the origin answers with a page that parses into results that share nothing
  with the query
- **THEN** the engine does not present them as an answer

### Requirement: Transport preparation is not charged to the query budget

Making an engine's transport ready — the session's warm-up visits — SHALL happen
before a query's latency budget starts, once per engine per process.

A warm-up that runs inside the query's budget makes the first search of a process pay
for preparation the later searches do not, and under a soft pool deadline it is
abandoned mid-flight and reported as an engine failure with no results.

#### Scenario: the first search of a process is not slower in outcome than the second
- **WHEN** a search runs in a fresh process
- **THEN** the engines' warm-up visits complete before the query clock starts
- **AND** the outcome is not `timed out` merely because preparation ran

#### Scenario: preparation happens once
- **WHEN** two searches run in one process
- **THEN** each engine's warm-up is performed during the first only

### Requirement: A decoy answer is retried once

When an engine parses a response and none of the results are about the query, the
engine SHALL make one further attempt on the same session before reporting what it
parsed. The retry SHALL be bounded so that a persistently blocked engine is not
re-requested indefinitely.

An engine can answer with a page titled by the query that holds ten results about
something else, and this is not a challenge: it needs a second request, not a browser.

#### Scenario: a decoy is asked again
- **WHEN** every parsed result fails the off-query test
- **THEN** the engine issues at most one more request
- **AND** reports the results of the better attempt

#### Scenario: a weak tail is not a decoy
- **WHEN** at least one result is about the query
- **THEN** no retry happens

#### Scenario: an empty answer is not a decoy
- **WHEN** the response parses into no results at all
- **THEN** the retry still happens at most once, and the empty answer is reported as
  an empty answer
