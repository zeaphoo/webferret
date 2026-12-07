# Spec Delta — fetch/budgets

## Purpose

`max_tokens_out` as a shared promise across the tools that return page text or extracted data.

## ADDED Requirements

### Requirement: A budget is an upper bound on the text it covers

`fetch` SHALL bound `markdown`; `crawl` SHALL spend one budget across `pages[].markdown` in order;
`extract` SHALL drop trailing table rows, selector matches or JSON-LD blocks. The JSON envelope
SHALL NOT be counted.

#### Scenario: A crawl page past the budget

- **WHEN** the aggregate budget is exhausted before a page
- **THEN** that page's `markdown` is empty
- **AND** its URL, title and depth are unchanged

#### Scenario: An extract cut is visible

- **WHEN** `extract`'s data is cut to fit the budget
- **THEN** `truncated` is `true`
- **AND** `warnings` names the cut
- **AND** no row is half-kept

### Requirement: An unbudgeted call is byte-identical

When no budget is set, the tool SHALL return the same payload it returned before this change.

#### Scenario: No budget

- **WHEN** `max_tokens_out` is unset
- **THEN** `truncated` and `warnings` are absent
