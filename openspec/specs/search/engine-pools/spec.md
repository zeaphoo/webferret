# search/engine-pools Specification

## Purpose
Which engines exist: the second result shape image engines produce, how the payload's image array is built from it, and the two ways an engine can be conditional — opt-in until named, or absent until its key is set.

## Requirements

### Requirement: An image result travels with its source page and its dimensions

A result produced by an image engine SHALL report the asset URL, the source page as `url`,
and — when the engine supplies both — the pixel dimensions and a thumbnail.

A single dimension SHALL NOT be reported: width and height travel together or not at all.

#### Scenario: a dimension pair is all or nothing
- **WHEN** an engine reports a width but no height
- **THEN** neither is present on the result
- **AND** the image is still returned, because its URL is what matters

### Requirement: The payload's image array is built from image results

`images[]` in a search response SHALL be populated from results carrying an asset URL — always
for an `images`-category call, and otherwise only when the caller asks for images.

#### Scenario: an images-category call returns the array
- **WHEN** a caller sends `category: images`
- **THEN** `images[]` is present even if the caller did not ask for it
- **AND** each entry carries the asset URL and the source page

#### Scenario: a general call does not carry images it was not asked for
- **WHEN** a general query returns a result that happens to have an image
- **THEN** `images[]` is absent unless the caller asked for images

### Requirement: An engine that needs a key is absent until the key is set

An engine that cannot work without a credential SHALL NOT appear in a pool when that
credential is unset, and SHALL appear when it is set. Absence SHALL be the configuration's
effect, not a per-query failure.

#### Scenario: no keys configured means the reference's token-free pools
- **WHEN** no Brave key and no GitHub token are configured
- **THEN** the code pool is the five token-free engines
- **AND** no Brave engine is dispatched

#### Scenario: a configured key adds its engine
- **WHEN** a Brave key is configured
- **THEN** the general pool includes Brave
- **AND** an images-category call includes the Brave image engine

### Requirement: The opt-in long-tail engines can be named

An engine marked opt-in SHALL NOT be dispatched for a default query, and SHALL be
dispatched when the caller names it.

#### Scenario: naming an opt-in engine works
- **WHEN** a caller passes an engine list containing a long-tail index
- **THEN** that engine is dispatched and appears in the telemetry

#### Scenario: a default query is unchanged
- **WHEN** no engines are named
- **THEN** the long-tail indexes are not dispatched
