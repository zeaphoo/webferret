# Spec Delta — search/reading

## Purpose

Reading result pages: when it happens, what a failed page means, how evidence and citations are
produced, and how the budget is spent.

## ADDED Requirements

### Requirement: A failed page is marked, never replaced

With `read: N`, the N named pages SHALL be the ones read. A failed read SHALL set
`results[].fetch_failed` and SHALL NOT cause a lower-ranked result to be read in its place.

#### Scenario: A blocked page

- **WHEN** the third of three read pages is blocked by a challenge
- **THEN** that result carries `fetch_failed: blocked_by_challenge`
- **AND** no other result gains `markdown_content` or evidence

#### Scenario: A timeout keeps the snippet

- **WHEN** a read times out and the result has a non-empty snippet
- **THEN** `markdown_content` is the snippet
- **AND** `content_from_snippet` is `true`
- **AND** `fetch_failed` still reports the timeout

### Requirement: Evidence is verbatim and addressable

Every `evidence[]` item SHALL carry an excerpt, the result's title and URL, a `citation_id`, a
`section_heading` that may be null, and a `source_span` whose character range addresses exactly
that excerpt in the page's markdown.

#### Scenario: The span slices back to the excerpt

- **WHEN** an evidence item's `source_span` is used to slice the page markdown
- **THEN** the result equals the item's `excerpt`

#### Scenario: Chrome is not evidence

- **WHEN** a page's blocks are only headings, table rows, fences or short list items
- **THEN** the page contributes no evidence item

### Requirement: Citations index the answer

When evidence survives, `citations[]` SHALL carry one entry per returned result, with a 1-based
`index`. `citation_id` SHALL be present only for a URL with evidence, and SHALL equal that URL's
highest-scoring evidence item's id.

#### Scenario: An unread result

- **WHEN** a result was not read or produced no evidence
- **THEN** its citation entry has no `citation_id`
- **AND** the entry is still present

### Requirement: The budget bounds page text

`max_tokens_out` SHALL bound the combined page text: evidence excerpts and, when
`include_full_markdown` is set, `results[].markdown_content`. The JSON envelope is not counted.

#### Scenario: Evidence past the budget is dropped

- **WHEN** the excerpt budget runs out
- **THEN** later evidence items are absent
- **AND** the sum of returned excerpt tokens is at most the budget

#### Scenario: A body past the budget is emptied

- **WHEN** `include_full_markdown` bodies exceed the budget
- **THEN** later bodies are empty strings
- **AND** their results keep URL and title
