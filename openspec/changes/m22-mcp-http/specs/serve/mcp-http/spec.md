# Spec Delta — serve/mcp-http

## Purpose

MCP over StreamableHTTP on the daemon, gated by the same policy as REST.

## ADDED Requirements

### Requirement: The daemon serves MCP at `/mcp`

`POST /mcp` SHALL accept a JSON-RPC message and answer with JSON or `text/event-stream`; `GET /mcp`
SHALL open the session's stream; `DELETE /mcp` SHALL end a session. Any other method SHALL be `405`
with `Allow: GET, POST, DELETE`.

#### Scenario: initialize
- **WHEN** an authenticated client posts `initialize`
- **THEN** the answer names `webferret` as the server and carries `Mcp-Session-Id`

### Requirement: Authentication precedes the protocol

The daemon SHALL apply the REST auth gate — bearer token, loopback `Host` allowlist, browser-`Origin`
refusal — before the MCP transport reads a body.

#### Scenario: no token
- **WHEN** no token is configured on the request
- **THEN** the response is `401` in the REST error envelope
- **AND** no session is created

### Requirement: Host validation names the deployment

The MCP transport SHALL accept `Host` values from `localhost`, `127.0.0.1`, `::1`, the bind host, and
`FERRET_SERVE_ALLOWED_HOSTS`. A `0.0.0.0` bind SHALL NOT imply a wildcard.

#### Scenario: a named deployment
- **WHEN** the daemon is bound to `0.0.0.0` and served as `tools.example.com`
- **THEN** `FERRET_SERVE_ALLOWED_HOSTS=tools.example.com` is required

### Requirement: `/sse` stays unserved

The legacy SSE transport SHALL remain a `404 whose reason names `/mcp` as the HTTP transport.

#### Scenario: an old client
- **WHEN** a client GETs `/sse`
- **THEN** it receives `404 not_found`
