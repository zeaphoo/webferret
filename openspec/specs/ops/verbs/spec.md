# ops/verbs Specification

## Purpose
Answering questions about the install rather than the web: what this machine can do, what is broken and the command that fixes it, whether the whole path works end to end, and whether a fetch target is safe to dial — with an absent capability named as absent rather than reported as working.

## Requirements

### Requirement: `status` reports what this install can do, including what it cannot

The system SHALL report `{status, version, searxng, reranker, embeddings, cache:{pages,bytes},
agents[]}` with the reference's field names and its mixed casing, and SHALL report an absent subsystem
as absent rather than as working.

#### Scenario: a fresh install

- **WHEN** no cache database exists
- **THEN** `cache` is `{pages: 0, bytes: 0}`
- **AND** the database is not created by asking
- **AND** `reranker` and `embeddings` are `missing`, not `ok`

#### Scenario: the client list

- **WHEN** `~/.cursor/mcp.json` contains `{"mcpServers": {"webferret": …}}`
- **THEN** the `cursor` row is `configured: true`
- **AND** every other client is reported, unwired, rather than omitted
- **AND** Claude Code's row says `(use \`claude mcp list\`)` because its state is not in a file
  this program can read

### Requirement: `health` asks a running daemon, and a missing daemon is a value

The system SHALL probe `<daemon_host>:<daemon_port>/health` and SHALL exit `1` with
`{status: "down", error}` when nothing answers.

#### Scenario: no daemon

- **WHEN** nothing listens on the configured port
- **THEN** the JSON body is `{"status": "down", "error": …}`
- **AND** the exit code is 1
- **AND** the error is a one-line reason, not a client error chain

#### Scenario: a daemon answers with an unknown state

- **WHEN** the body says `{"status": "vibing", …}`
- **THEN** it is a health failure, because the states are a closed set and a typo must not become an
  `ok` status

### Requirement: `doctor` names every subsystem and pairs each fix with its command

The system SHALL report `{status, exitCode, version, install_channel, checks[], fixes[]}` and SHALL
list a `fixable: true` check's command in `fixes`.

#### Scenario: a missing browser

- **WHEN** no browser is installed
- **THEN** the `browser` check is `skipped` and `fixable: true`
- **AND** `fixes` carries `ferret browser install`

#### Scenario: subsystems this build does not have

- **WHEN** `doctor` runs
- **THEN** `searxng`, `reranker`, `embeddings` and `breakers` are reported `skipped` with a reason each,
  rather than omitted

#### Scenario: an unwritable data directory

- **WHEN** the data directory cannot be created
- **THEN** `status` is `failed` and `exitCode` is 1
- **AND** the check is `fixable: false` and no command is invented for it

### Requirement: `verify` exits 1 only on a hard failure

The system SHALL report `{status, capabilities[], mcpWiringResults[], allPassed, hardFailureCount}` over
the five capabilities `search`, `fetch`, `extract`, `synthesis`, `mcp-wiring`, and SHALL count `fail`
only.

#### Scenario: synthesis is not a capability here

- **WHEN** `verify` runs in this build
- **THEN** `synthesis` is `skipped` with a reason naming the absence
- **AND** it does not increment `hardFailureCount`

#### Scenario: every capability skipped or passed

- **WHEN** no capability reports `fail`
- **THEN** `allPassed` is true and the exit code is 0

### Requirement: a fetch is refused by name before it is refused by address

The system SHALL run the literal SSRF guard on every `fetch`, then resolve the hostname and run every
resolved address back through the same guard, before opening a socket. Loopback SHALL remain allowed;
`169.254/16` SHALL remain refused in every mode.

#### Scenario: a metadata alias

- **WHEN** the URL is `http://metadata.google.internal/…`
- **THEN** the fetch is refused with `ssrf_metadata` and no request is made

#### Scenario: a public name resolving to a blocked address

- **WHEN** the name resolves to `169.254.169.254` or `10/8`
- **THEN** the fetch is refused, and the reason names the hostname and the address

#### Scenario: a local dev server

- **WHEN** the URL is `http://127.0.0.1:8080/`
- **THEN** the guard allows it and the fetch fails at the socket if nothing is listening

#### Scenario: a non-http scheme

- **WHEN** the URL is `file:///etc/passwd`
- **THEN** the fetch is refused with `ssrf_bad_protocol`

### Requirement: redirect hops and rebinding are named as uncovered

The resolved guard SHALL NOT claim coverage it does not have: redirect hops are not re-checked and the
socket is not pinned to the validated address, and both are stated in the code that would have to
change.

#### Scenario: a public URL redirecting to metadata

- **WHEN** a public URL answers `302` to `http://169.254.169.254/`
- **THEN** the hop is not re-checked, and the limitation is documented rather than assumed away
