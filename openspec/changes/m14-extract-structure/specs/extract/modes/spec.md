# Spec Delta — extract/modes

## ADDED Requirements

### Requirement: `structured` composes what the other modes surface

`mode: structured` SHALL return `tables` (identical to `mode: tables`), `definitions`, `jsonld`,
`chart_hints` and `key_value_pairs`, each capped and deduplicated.

#### Scenario: a page with every structure
- **WHEN** the page carries a data table, a `<dl>`, JSON-LD, an SVG with a caption and `itemprop`
  values
- **THEN** every key is populated from those sources
- **AND** no list exceeds 200 items

#### Scenario: no structure
- **WHEN** the page has none of them
- **THEN** `data` is an object whose arrays are empty
- **AND** the response is not an error

### Requirement: `brand` reports only what a source said

`mode: brand` SHALL return name, tagline, description, logo, favicon, OG image, colours, fonts and
social links only when a source emitted them, with `provenance` naming the logo, colour and font
sources.

#### Scenario: a favicon is not a logo
- **WHEN** the page declares a favicon and no logo source
- **THEN** `favicon_url` is present
- **AND** `logo_url` is absent

#### Scenario: no brand sources
- **WHEN** the page has no name, mark, colour, font or social source
- **THEN** only the conventional `favicon_url` is present
- **AND** `provenance` is absent

### Requirement: A named shape is extracted only when the page has it

`mode: schema` with `named_schema` SHALL return the shape's fields for one of the seven known names,
and SHALL report `No <Shape> data found on page` when the required fields are absent.

#### Scenario: a product with no currency
- **WHEN** an offer carries a price and no currency
- **THEN** `price` is absent

#### Scenario: an unknown shape
- **WHEN** `named_schema` is not one of the seven
- **THEN** the call is refused before any fetch, listing the valid values

#### Scenario: named schema without schema mode
- **WHEN** `named_schema` is set and `mode` is not `schema`
- **THEN** the call is refused with `named_schema requires mode=schema`

### Requirement: A caller-supplied JSON Schema stays refused

`mode: schema` without `named_schema` SHALL return an empty `data` and a notice naming the working
spellings, rather than a different shape under the requested name.
