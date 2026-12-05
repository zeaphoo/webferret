# extract/modes Specification

## Purpose
What one page can be asked for: its own metadata, one CSS selection, or every data table — each mode reporting what it ran and refusing, rather than substituting, a mode it does not have.

## Requirements

### Requirement: Extraction reports the mode it ran and where the page came from

An `extract` response SHALL report `mode`, the URL the page was actually read from (after
any redirect), and the time the extraction took.

#### Scenario: a redirected URL is reported as it was read
- **WHEN** the requested URL redirects
- **THEN** `source_url` is the URL after the redirect, not the one asked for

### Requirement: Metadata is the page's own description of itself

`mode: metadata` SHALL return the page's title, description, author, date, keywords,
OpenGraph image and type, canonical URL, and every JSON-LD block. Each field SHALL be
absent when the page does not carry it, and the fallback chains SHALL match the reference's
(description: meta → og → twitter; image: og → og:secure → twitter).

#### Scenario: a fallback field is found when the primary is missing
- **WHEN** a page carries only `twitter:image`
- **THEN** `og_image` is set from it

#### Scenario: a broken JSON-LD block does not lose the others
- **WHEN** one JSON-LD script contains invalid JSON and another is valid
- **THEN** the valid block is returned and the broken one is skipped

#### Scenario: arrays and @graph wrappers are flattened
- **WHEN** a JSON-LD script holds an array or an `@graph` object
- **THEN** its members are returned individually

### Requirement: A selector returns one value or many

`mode: selector` SHALL return a string for a single match and an array for `multiple`, and
SHALL report an invalid selector as an error rather than an empty result.

#### Scenario: one match is a string
- **WHEN** the selector matches exactly one element and `multiple` is false
- **THEN** `data` is a string

#### Scenario: many matches are an array
- **WHEN** `multiple` is true
- **THEN** `data` is an array of every match's text, in document order

### Requirement: Tables excludes chrome, layout and nested duplication

`mode: tables` SHALL return every data table on the page, skipping navigation and metadata
boxes, layout wrappers, and rows that exist only to hold a nested table. A headerless table
SHALL get synthesised `col_N` column names. A page with no data table SHALL report the
reference's message rather than an empty array.

#### Scenario: a navbox is not a table
- **WHEN** the page carries a table with a `navbox` class
- **THEN** it does not appear in the result

#### Scenario: a nested grid is extracted once
- **WHEN** a table's row contains only another table
- **THEN** only the inner table is returned

#### Scenario: a page with no tables says so
- **WHEN** the page has no data table
- **THEN** `data` is an empty object and `error` is `No tables found on page`

### Requirement: An unimplemented mode names itself

A mode this build does not implement SHALL return no data and a message naming the mode
and the modes that work. It SHALL NOT return another mode's output under the requested
mode's name.

#### Scenario: asking for a mode nobody built
- **WHEN** a caller asks for `mode: schema`
- **THEN** the response carries a notice naming `schema` as unimplemented
- **AND** names the modes that are available
