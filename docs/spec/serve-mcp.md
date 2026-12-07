# MCP over HTTP (`/mcp`)

`ferret serve` answers the Model Context Protocol at `/mcp` using **StreamableHTTP** — the transport
the MCP spec replaced SSE with. It is the same eight tools, the same handlers and the same envelopes
as `ferret mcp` (stdio); only the transport differs.

The protocol itself is implemented by `rmcp`'s `StreamableHttpService`. This daemon owns three things
around it: authentication, the method gate, and the `Host` allowlist.

## Endpoint

| method | meaning |
|---|---|
| `POST /mcp` | one JSON-RPC message; the answer is JSON or a `text/event-stream` |
| `GET /mcp` | open the server-sent stream for an existing session |
| `DELETE /mcp` | end a session |

Anything else is `405` with `Allow: GET, POST, DELETE`. The request needs
`Accept: application/json, text/event-stream` and `Content-Type: application/json`, as the protocol
requires; a client that omits them gets the protocol's own error, not a REST envelope.

## Authentication runs first

`/mcp` is gated by the **same** rules as REST, and the gate runs before a single protocol byte is
read (`docs/spec/serve-auth.md`):

- a token configured → `Authorization: Bearer <token>` required; missing or wrong is `401` in the
  REST error envelope;
- a loopback-open daemon → the `Host` must be on the loopback allowlist and an `Origin` header is
  refused (a browser page is not an MCP client);
- an unauthenticated remote bind is the same explicit opt-in as REST.

An error here is a REST-shaped envelope, because a client that cannot authenticate has not started a
protocol session and has no JSON-RPC channel to read an error from.

## The Host allowlist

`rmcp` refuses a `Host` it was not told about, which is the DNS-rebinding defence. The list is:

- `localhost`, `127.0.0.1`, `::1`;
- the `--host` value the daemon bound;
- whatever `FERRET_SERVE_ALLOWED_HOSTS` names (comma-separated, `host` or `host:port`).

A bind of `0.0.0.0` does **not** auto-allow every name: a public deployment must name its hostname.
A `Host` mismatch is refused by `rmcp` with a `403`, after the daemon's own gate passed.

## Sessions

The session manager is in-process (`LocalSessionManager`) and legacy session mode is on: `initialize`
returns an `Mcp-Session-Id` header, later messages carry it, and `DELETE` ends it. A single daemon is
one process, so an in-memory store is the right scope; a horizontally scaled deployment would need
`rmcp`'s external session store, which this build does not configure.

## Body size

`rmcp` caps an MCP request body at 4 MiB. That is a protocol-level cap, separate from the REST route
caps in `docs/spec/serve-limits.md`: an MCP message is a JSON-RPC envelope, not a tool body.

## What is not served

`/sse` — the legacy transport — remains a `404` with a documented reason. `/mcp` is the HTTP MCP
transport, and running both would mean two protocols claiming to be the same client connection.
`/compat/firecrawl` remains absent for its own reason (`docs/spec/serve-routing.md`).

## Startup

The daemon prints the HTTP MCP endpoint alongside the REST base:

```
MCP (StreamableHTTP): http://127.0.0.1:3333/mcp  (stdio: `ferret mcp`)
```

## Acceptance

| pin | means |
|---|---|
| no token → `401` before a session exists | `tests/mcp_http.rs` |
| `initialize` returns a session id and `serverInfo.name: webferret` | same |
| `tools/list` returns the eight tool names | same |
| `DELETE` ends the session (`200`/`202`/`204`) | same |
| `PUT /mcp` is `405` with an `Allow` header | same |
| `GET /sse` is `404` | same |
| `/mcp` never reaches the REST router | `router::tests::the_unserved_paths_are_recognised_with_their_subpaths` |
