# Spec Delta — fetch/view

## ADDED Requirements

### Requirement: A requested section is the body, or the body is empty

`fetch` SHALL accept `section` and `section_index`. When the section is found, the markdown SHALL be
that section and `metadata.section_matched` SHALL be `true`. When it is not found, the markdown
SHALL be empty and `section_matched` SHALL be `false`.

#### Scenario: a child heading stays in the section
- **WHEN** `section` names a level-2 heading with a level-3 child
- **THEN** the child is part of the returned section

#### Scenario: a missing section
- **WHEN** no heading matches
- **THEN** the markdown is empty
- **AND** `section_matched` is false
- **AND** the call is not an error

### Requirement: A character bound prefers a boundary near the end

`max_content_chars` SHALL cut the markdown to at most that many characters, taking a paragraph or
heading boundary only when it lies in the last 30% of the head, and appending the truncation
marker.

#### Scenario: a boundary in the first third
- **WHEN** the only boundary is early
- **THEN** the cut is hard and more content is kept

### Requirement: Cache-only reads never dial

`mode: cache` SHALL serve the stored row, stale or not, and SHALL NOT make a network request. A miss
SHALL be a `cache_miss` failure with a hint to fetch the page first.

#### Scenario: an empty store
- **WHEN** `mode=cache` is used for a URL never read
- **THEN** the response is a `cache_miss` error envelope
- **AND** no request is attempted

### Requirement: Stealth is refused, not approximated

`mode: stealth` SHALL be refused with a sentence naming the missing capability and `render_js`.

#### Scenario: asking for stealth
- **WHEN** a caller sets `mode: stealth`
- **THEN** the call is refused before any fetch

### Requirement: A PDF is returned as text

A response whose content type contains `pdf` or whose bytes start with `%PDF` SHALL be returned as
its extracted text. A document that cannot be extracted SHALL fall back to the byte-serving path
rather than failing the read.

#### Scenario: a text PDF
- **WHEN** the server returns a PDF with a text layer
- **THEN** `markdown` contains that text

#### Scenario: an unreadable PDF
- **WHEN** the bytes claim to be a PDF but cannot be parsed
- **THEN** the fetch succeeds with the byte fallback

### Requirement: The view is a request-only surface

`section`, `section_index`, `max_content_chars` and `mode` SHALL NOT add a required response field.
`metadata.section_matched` SHALL be absent unless `section` was set.
