# Spec Delta — search/filters

## Purpose

Domain, phrase, date and time-window narrows: where they apply, what they do to counts and status,
and what they mean for the answer cache.

## ADDED Requirements

### Requirement: Narrows apply after fusion and before counting

A narrow SHALL be applied to the fused result set before `dedup_kept`, `engines_used`, `status`
and truncation are computed.

#### Scenario: A filtered engine is not a contributor

- **WHEN** every result from one engine is removed by a domain filter
- **THEN** that engine's `dedup_kept` is `0`
- **AND** it does not appear in `engines_used`

### Requirement: A filter that removes everything is empty

A narrow that removes every result SHALL produce `status: empty` and `reason: no_results`, even if
an engine failed.

#### Scenario: An impossible exclude

- **WHEN** `exclude_domains` matches every result and one engine also failed
- **THEN** `status` is `empty`, not `failed`

### Requirement: Host matching respects the subdomain boundary

`include_domains` and `exclude_domains` SHALL match a host that is exactly an entry or a subdomain
of it. An exclude SHALL win over an include.

#### Scenario: A string suffix is not a subdomain

- **WHEN** the include list is `ample.com`
- **THEN** `example.com` does not match

### Requirement: Dates are inclusive and undated results pass

`from_date` and `to_date` SHALL be inclusive `YYYY-MM-DD` bounds on a result's known publication
date. A result with no date SHALL pass. `time_range` SHALL resolve to a `from_date` and SHALL NOT
be combined with one.

#### Scenario: A malformed date

- **WHEN** `from_date` is not `YYYY-MM-DD`
- **THEN** the call is refused with a sentence naming the field

### Requirement: The answer cache never holds a narrowed answer

A narrowed call SHALL NOT read or write the answer cache for the bare query. A cache replay SHALL
apply the current call's narrows.

#### Scenario: No contamination

- **WHEN** a search with `include_domains` runs, then the same query without it
- **THEN** the second call dispatches engines instead of replaying the narrowed subset
