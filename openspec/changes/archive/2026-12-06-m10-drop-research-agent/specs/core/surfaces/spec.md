# Core surfaces

## ADDED Requirements

### Requirement: The tool catalogue is a fixed, asserted set

The build SHALL expose the reference's tools minus `research` and `agent`, and the tool catalogue
SHALL be asserted so a tool appearing or disappearing is a failing test.

#### Scenario: the catalogue

- **WHEN** a client lists tools
- **THEN** it sees eight: `search`, `fetch`, `extract`, `crawl`, `diff`, `find_similar`, `cache`,
  `watch`
- **AND** the count is asserted with the removal named in the assertion message

#### Scenario: A removed tool leaves nothing behind

- **WHEN** a client posts to a route whose tool was removed
- **THEN** the status is 404 `not_found`, like any other route that is not served
- **AND** no OpenAPI path, clamp row or timeout row names it

### Requirement: The contract covers every tool

The contract SHALL be derived from the captures of the tools the build serves. Removing a tool
removes its captured responses and its generated types together, so the contract cannot describe a
payload no tool produces.

#### Scenario: derivation

- **WHEN** the contract is derived
- **THEN** it covers 119 captures across eight tools
- **AND** no generated type module exists for a removed tool

### Requirement: A removed tool leaves no half-wired surface

Removing a tool SHALL remove its MCP tool, its parameter type, its handler, its CLI command, its REST
route, its OpenAPI entry, its response-field list and its clamp row — because any one of those left
behind is a route that answers or a schema that promises.

#### Scenario: the shared structures

- **WHEN** the tool list is read
- **THEN** it is the single source for the MCP catalogue, the REST route table and the OpenAPI paths
- **AND** a tool absent from it is absent from all three

### Requirement: Removal is recorded against the reference, not silently edited

The serve parity suite SHALL compare against the reference's captured output minus an explicit
`REMOVED_TOOLS` list.

#### Scenario: the discovery index

- **WHEN** the suite compares `/v1/tools`
- **THEN** it subtracts exactly the removed tools from the captured rows
- **AND** asserts the remaining rows match in name, endpoint and order
