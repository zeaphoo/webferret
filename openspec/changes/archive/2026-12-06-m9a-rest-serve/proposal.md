# m9a-rest-serve

## Why

`ferret mcp` speaks the protocol over stdio, which is what a coding agent wants. It is not what a
service wants: a container, a script, a second process, or anything that would rather talk to a port
than manage a child process's pipes. The reference's `serve` gives it a REST surface; this is that
surface, REST only.

The ten requests were captured **before** any of this was written (`m9-ops-verbs` took them), for the
usual reason: the reference is version pinned, and a capture is cheaper than an argument about what a
405 body says.

## What changes

- **`ferret-mcp::handlers`** — the ten tool bodies move out of the `#[tool]` methods and return a
  [`Reply`] (a JSON value plus "is this a failure") instead of a `CallToolResult`. The `#[tool]`
  methods become four-line wrappers, and `call_tool_json` dispatches by name for a non-MCP surface.
  This is the load-bearing change: it is what lets REST and MCP call the same function with the same
  parameter type rather than two implementations of ten tools.
- **`crates/ferret-serve`** — `auth` (bind gate + request gate), `errors` (the envelope and the
  status tables), `limits` (body caps, route deadlines, concurrency slots, the clamp table), `openapi`
  (the two discovery documents), `router` (the route table as a function), and `lib` (the only code
  that knows about sockets).
- **`ferret serve`** — `--port`, `--host`, `--allow-unauthenticated`; the bind gate runs before the
  socket opens, and the startup lines name what is *not* served.
- **`ferret-config`** — nothing new: the daemon host and port landed in `m9-ops-verbs`, and
  `FERRET_API_TOKEN`/`FERRET_API_TOKEN_FILE` are the reference's own names.

## Explicitly not covered

- **`/mcp` (StreamableHTTP) and `/sse`** — this build's MCP transport is stdio. Both routes are 404s
  with a documented reason, printed at startup, because a route that answered a different protocol
  under the same name would be worse than an honest 404.
- **The Firecrawl-compat shim** (`/compat/firecrawl/*`). The reference serves it only behind
  Firecrawl compatibility enabled and 404s otherwise, which is exactly what this build always does.
- **Graceful shutdown, request logging, TLS.** Ctrl-C stops the acceptor; a request in flight is
  dropped with the process. A daemon that terminates TLS belongs behind a proxy, and the reference
  says the same by not doing it either.
- **Streaming responses.** Every payload is one JSON document, as the reference's are.

## What parity means here

Ten captured requests, replayed against `Router::handle` with **no port bound** — the router is a
function, so this is an offline suite, not a flake waiting for a free port.

Compared: status codes, `Allow` on the 405, `error_reason` and `stage` on every refusal, the whole
`/v1/diff` body value for value (a diff is a pure function of its inputs), the ten-item tool index with
its order and endpoints, and the OpenAPI path set, per-path methods, error-envelope schema and error
status list.

The five documented differences are asserted to be exactly the ones the suite skips: `browsers` (no
managed Chrome on this host), `uptime_seconds` (a clock), the OpenAPI `info` block (a different title
and version), the prose of a validation message (ajv's `must be object` versus serde naming the type it
found), and JSON key order (objects are unordered).
