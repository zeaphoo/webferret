# Spec Delta — core/response-contract

## Purpose

One new machine-failure code, and why it belongs to that class.

## ADDED Requirements

### Requirement: `auth_unavailable` is a machine failure

`use_auth` with no usable session — unset variables, a missing or malformed state file, an
unreachable CDP endpoint, or cookies the browser refuses — SHALL fail with `auth_unavailable`.

#### Scenario: the class decides everything
- **WHEN** a caller gets `auth_unavailable`
- **THEN** REST answers 503, by the machine-failure class
- **AND** the failure never settles a cache read: the same URL is readable once the session exists
