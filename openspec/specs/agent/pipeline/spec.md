# agent/pipeline Specification

## Purpose
Planning and gathering without a model: a prompt becomes queries and seed URLs, results are merged on URL and re-ranked by the reference's own brand-collision measures, pages are fetched within a budget, and the answer is a quotation of what was gathered with `sampling_supported: false` — the reference's own ladder, stopping at the rung this build has.

## Requirements

### Requirement: A prompt becomes work without a model

The system SHALL decompose a prompt into search queries and seed URLs using the reference's keyword
fallback, and SHALL report which planner ran.

The fallback SHALL produce four shapes: every content word as one query, the two halves of a prompt
with four or more content words, up to three adjacent word pairs as one query, and the long or
capitalised words. Queries SHALL be deduplicated, capped at five and truncated at 250 characters.

#### Scenario: a concept question

- **WHEN** the prompt is `what is a visibility map in postgres`
- **THEN** the plan carries five searches, the first being every content word
- **AND** the plan step reads `Generated 5 searches, 0 URLs (keyword extraction)` — the sentence the
  reference emitted for the same prompt

#### Scenario: a URL in the prompt

- **WHEN** the prompt contains `https://en.wikipedia.org/wiki/SQLite`
- **THEN** that URL is a seed, trailing punctuation stripped
- **AND** it does not appear inside any generated query

#### Scenario: a prompt with no content words

- **WHEN** every word in the prompt is a stopword
- **THEN** the raw prompt is the single search
- **AND** the plan notes say the raw prompt was used

### Requirement: Candidate URLs that cannot be sources are dropped, with the reason

The system SHALL drop candidates whose URL is not http(s), that are redirect wrappers
(`duckduckgo.com/l/…`, `r.jina.ai/<url>`), or whose host is on the reference's blocklist or under it.
Each dropped candidate SHALL record `invalid_url` or `blocklisted_domain`.

#### Scenario: a redirect wrapper and a blocklisted host

- **WHEN** a candidate is `https://duckduckgo.com/l/?uddg=…`
- **THEN** it is dropped as `invalid_url`
- **WHEN** a candidate is `https://zhidao.baidu.com/question/1`
- **THEN** it is dropped as `blocklisted_domain`
- **AND** `https://notzhihu.com/x` is kept: a subdomain match is on label boundaries

### Requirement: Seed URLs are fetched before search results

The system SHALL queue the caller's seed URLs ahead of anything a search finds, so the page budget
truncates search hits rather than the pages the caller named.

#### Scenario: a budget of one page with one seed

- **WHEN** the caller supplies one seed URL and `max_pages` 1
- **THEN** the seed is the only page fetched, even when the search found ten results

### Requirement: Results are merged on URL and re-ranked by the agent's own measures

The system SHALL merge raw engine results on the normalised URL, keeping each page's highest score
and every engine that reported it, then multiply each score by the reference's
`domainQualityScore` and `(0.5 + 0.5 * lexicalAlignment)` and sort descending.

#### Scenario: a brand host against a relevant page

- **WHEN** `amazon.com` and `tokio.rs` both answer a query about Rust async runtimes with the brand
  page ranked first
- **THEN** the brand page's score is multiplied by `0.2` and it sorts below `tokio.rs`

#### Scenario: an empty prompt

- **WHEN** the prompt is whitespace
- **THEN** the result order is unchanged

### Requirement: The budget stops scheduling rather than aborting work in flight

The system SHALL check the time budget before each search query and before each fetch. A fetch that
does start SHALL be given at least one second and at most fifteen seconds.

#### Scenario: the budget is already spent

- **WHEN** the deadline has passed and URLs remain
- **THEN** the remaining pages are reported as `fetched: false` with `budget exceeded`
- **AND** the step list still reports how many were fetched

### Requirement: The response never claims a model wrote it

Every response SHALL carry `sampling_supported: false`, and the fallback result SHALL open with
`## Results: <prompt>` followed by the source count. When no source yielded content the result SHALL
count the attempts and quote up to three failure reasons.

#### Scenario: every fetch failed

- **WHEN** one candidate page failed to fetch
- **THEN** the result is `Attempted 1 page(s) but 1 fetch(es) failed (e.g. fetch failed). 0 of 1
  pages yielded content — try again with a broader query, different URLs, or check upstream
  availability.`
- **AND** `warning` is `fetch failed for all 1 candidate page(s); no content available for
  synthesis`

#### Scenario: no data at all

- **WHEN** the plan produced no URLs and no search results
- **THEN** the result is `No data could be gathered for this request.`

### Requirement: A schema request is refused in the open

The system SHALL return a free-text result plus a `warning` naming structured extraction as
unimplemented when `schema` is present, rather than emitting a typed object that does not match the
request.

#### Scenario: schema requested

- **WHEN** `schema` is `{"type":"object","properties":{"name":{"type":"string"}}}`
- **THEN** `result` is the fallback listing
- **AND** `warning` names the gap and `extract --mode schema`

### Requirement: Input limits are refusals, not clamps

The system SHALL refuse `max_pages` outside `1..=100` and `max_time_ms` outside `1..=600000` with the
reference's sentences, SHALL refuse an unparseable URL, SHALL refuse a URL the fetch SSRF guard
rejects, and SHALL refuse any `citation_format` other than `numbered`.

#### Scenario: over the caps

- **WHEN** `max_pages` is 500
- **THEN** the refusal reads `max_pages must be at most 100`
- **WHEN** `max_time_ms` is 700000
- **THEN** the refusal reads `max_time_ms must be at most 600000`

#### Scenario: a cloud metadata target

- **WHEN** a seed URL is `http://169.254.169.254/latest/meta-data/`
- **THEN** the request is refused by the SSRF guard before anything is queued
- **AND** a loopback seed is allowed: the local-dev promise, shared with `fetch`

### Requirement: Evidence is built before any body is cleared

The system SHALL build one evidence item per source with content, from the full markdown, before
honouring `include_full_markdown: false` by clearing bodies, and SHALL spend `max_tokens_out` across
the whole response.

#### Scenario: the default response

- **WHEN** `include_full_markdown` is not set
- **THEN** every source's `markdown_content` is empty
- **AND** its evidence excerpt is not, and carries a citation id derived from URL and offset

#### Scenario: the envelope is exceeded

- **WHEN** the response exceeds `max_tokens_out`
- **THEN** tail evidence is dropped, then tail sources, and only then is the prose tightened
- **AND** `steps` and timing fields are never dropped
