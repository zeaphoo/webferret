# Spec Delta — watch/selector

## Purpose

A watch's `selector` scopes the text that is hashed and diffed.

## ADDED Requirements

### Requirement: The selector scopes the check

A watch job with a `selector` SHALL hash and diff the text of every element the selector matches,
joined in document order, with internal whitespace collapsed.

#### Scenario: Two matching blocks
- **WHEN** two elements match
- **THEN** both contribute, in document order

#### Scenario: Whitespace-only changes
- **WHEN** only indentation inside a matching element changes
- **THEN** the check reports no change

### Requirement: A selector that cannot be applied is a failed check

An unparseable selector, a selector that matches nothing, or a read that produced no markup SHALL
be reported as a failed check with an `error`, not as an empty view.

#### Scenario: A renamed container
- **WHEN** the selector matches nothing on the new page
- **THEN** the check fails with a sentence naming the selector
- **AND** its previous hash is kept
