# search/verticals Specification

## Purpose
How a query becomes a pool: the classifier's rules in the reference's order, the date bounds a query can carry, and the six engine pools with their weights, quality tiers and opt-in flags.

## Requirements

### Requirement: A query is routed to one of six verticals

The classifier SHALL reproduce the reference's rules in the reference's order:
`papers`, then a hard `code` signal, then a language token together with a how-to verb,
then `docs`, then `news`, else `general`. A caller-supplied `category` SHALL win over the
classifier.

#### Scenario: a paper signal wins over everything
- **WHEN** a query contains `arxiv`, `paper`, `doi` or `preprint`
- **THEN** the vertical is `papers`

#### Scenario: a docs word does not rescue an error query
- **WHEN** a query carries both an error-shaped token and a documentation word
- **THEN** the vertical is `general`, not `docs`

#### Scenario: a language token alone is not a code signal
- **WHEN** a query names a language but has no how-to verb
- **THEN** it is not routed to `code` on that evidence alone

#### Scenario: the caller decides
- **WHEN** a caller supplies a category
- **THEN** that vertical is used regardless of what the classifier would say

### Requirement: An error token is told apart from an ordinary acronym

Two predicates over the same tokens SHALL be distinguished: a broad one that finds every
quotable code-shaped token, and a strict one that recognises only genuinely error-shaped
forms. Only the strict one may change routing.

#### Scenario: ordinary acronyms are not errors
- **WHEN** the query contains `HTTPS`, `README`, `NGINX`, `GRAPHQL`, `OAUTH2` or `SQLITE`
- **THEN** the strict predicate is false
- **AND** the broad predicate finds the token

#### Scenario: an errno or a status code is an error
- **WHEN** the query contains `ENOENT`, `ERR_PNPM_OUTDATED_LOCKFILE`, `SQLSTATE 23505` or
  `TypeError`
- **THEN** the strict predicate is true

### Requirement: A relative or absolute date in the query yields a date bound

The classifier SHALL extract a date range from the query's own words, covering
`between X and Y`, `from X to Y`, `since Y`, `in/after/starting Y`, `before Y`,
`last N <unit>`, `past N <unit>`, `today`, `yesterday`, `this week`, `this month` and
`this year`.

#### Scenario: a range is inclusive of both years
- **WHEN** the query says `between 2020 and 2023`
- **THEN** the bound is `2020-01-01` to `2023-12-31`

#### Scenario: a reversed range is not a range
- **WHEN** the query says `between 2023 and 2020`
- **THEN** no bound is produced

#### Scenario: relative dates are computed from the clock the caller supplies
- **WHEN** the query says `last 3 days` and the caller injects a fixed clock
- **THEN** the bound is three days before that clock, and the result is deterministic

### Requirement: A vertical selects its own engine pool

Each vertical SHALL have its own pool, with per-engine weight, quality and an `optIn`
flag. An engine that is `optIn` SHALL NOT run unless the caller names it. A secondary
engine SHALL contribute results without being able to outvote the vertical's own engines.

#### Scenario: a news query does not dispatch the general pool's engines
- **WHEN** a query routes to `news`
- **THEN** the engines dispatched are the news pool's
- **AND** Bing and Wikipedia are not among them unless the pool names them

#### Scenario: a named engine overrides the pool
- **WHEN** the caller passes an engine allowlist
- **THEN** only those engines run, regardless of vertical

#### Scenario: an opt-in engine is inert by default
- **WHEN** no engine is named and the query is general
- **THEN** the opt-in long-tail engines are not dispatched
