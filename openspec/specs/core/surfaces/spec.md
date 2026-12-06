# core/surfaces Specification

## Purpose
How one payload becomes the CLI's document, the MCP's frame and the stream-answer shape — three projections modelled explicitly rather than as one JSON blob.

## Requirements

### Requirement: One payload, three projections, no fourth

The CLI, the MCP transport and the streaming projection MUST be derived from one
typed payload. A field added to the payload appears in all projections without a
second edit, except where a projection is documented to reshape it.

#### Scenario: A degraded search over the CLI

- **WHEN** a search carries a synthesis or degradation message
- **THEN** the CLI prints it under `warning`

#### Scenario: A degraded search over MCP

- **WHEN** the same search is served over MCP
- **THEN** the message appears under `notice`
- **AND** an existing `notice` is merged rather than overwritten

#### Scenario: The streaming projection

- **WHEN** `format=stream_answer` is requested
- **THEN** the synthesized text appears under `stream`
- **AND** every other payload field is preserved alongside it

### Requirement: The CLI emits one JSON document on stdout

Every tool subcommand invoked with `--json` MUST write exactly one JSON document
to stdout, and nothing else. Diagnostics, progress and logs MUST go to stderr.

#### Scenario: Piping the output

- **WHEN** a tool subcommand runs with `--json` and its stderr is discarded
- **THEN** stdout parses as a single JSON value
- **AND** it contains no log lines or warnings

#### Scenario: A tool fails

- **WHEN** a tool subcommand fails
- **THEN** stdout still parses as one JSON document describing the failure
- **AND** the process exits non-zero

### Requirement: Exit codes distinguish success, tool failure and usage error

A script MUST be able to tell a bad invocation from a failed operation without
parsing output.

#### Scenario: Successful tool run

- **WHEN** a tool subcommand completes
- **THEN** the exit code is `0`

#### Scenario: The tool ran but failed

- **WHEN** a tool subcommand returns a failure envelope
- **THEN** the exit code is `1`

#### Scenario: The invocation itself was wrong

- **WHEN** a subcommand is unknown or a required argument is missing
- **THEN** the exit code is `2`
- **AND** the usage text goes to stderr

### Requirement: The tool catalogue is a fixed, asserted set

The build MUST expose a fixed set of tools, and a test MUST assert the size of that set so a tool
appearing or disappearing is a failing test rather than a quieter catalogue.

#### Scenario: A client lists tools

- **WHEN** any MCP client sends a list-tools request
- **THEN** it receives the build's tools, each with a name, description and input schema
- **AND** the count is asserted, with the reason for any difference from the reference named in the
  assertion message

### Requirement: MCP tool schemas are derived from the Rust types

Every tool exposed over MCP MUST take an input struct that derives its JSON Schema,
and the server MUST refuse to start if a tool is registered without one.

#### Scenario: A client lists tools

- **WHEN** any MCP client sends a list-tools request
- **THEN** every tool carries a non-empty name, description and input schema
- **AND** the schemas are generated from the parameter structs, not hand-written

#### Scenario: A tool is missing its schema

- **WHEN** a tool is registered without a derivable input schema
- **THEN** the build fails rather than the server advertising an incomplete tool

### Requirement: A tool failure over MCP is a stage envelope, not a payload

The MCP transport MUST return the stage envelope for a failed tool call and MUST
flag the result as an error, matching the reference's documented shape.

#### Scenario: A fetch fails over MCP

- **WHEN** the fetch tool cannot read a page
- **THEN** the result is `{ error, error_reason, stage, hint? }`
- **AND** `error` is a machine code, not prose
- **AND** the result is flagged as an error

#### Scenario: A search degrades over MCP

- **WHEN** a search succeeds with some engines failed
- **THEN** the result is the search payload, not an envelope
- **AND** the result is not flagged as an error, because `partial` is a success

### Requirement: stdout is reserved for the protocol

When serving MCP over stdio, the process MUST NOT write anything to stdout except
protocol frames.

#### Scenario: A log line during startup

- **WHEN** the server logs during startup
- **THEN** the line goes to stderr
- **AND** a client's first protocol read is not corrupted by it

#### Scenario: A panic

- **WHEN** a task panics while serving
- **THEN** the message goes to stderr
- **AND** stdout remains a clean protocol stream
