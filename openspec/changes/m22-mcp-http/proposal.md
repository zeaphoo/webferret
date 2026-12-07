# Proposal — m22: MCP over StreamableHTTP

## Why

`ferret serve` shipped REST only, with `/mcp` a documented 404: the reference serves MCP over HTTP,
and a client that cannot spawn `ferret mcp` as a child process (a hosted agent, a container, a remote
editor) had no way to reach the tools over the network.

The honest 404 was right while the transport was missing. It is now the missing piece.

## What Changes

- `POST /mcp` answers JSON-RPC over **StreamableHTTP**, `GET /mcp` opens the server-sent stream, and
  `DELETE /mcp` ends a session — via `rmcp`'s `StreamableHttpService`.
- The daemon's auth gate runs before the protocol: bearer token, loopback `Host` allowlist, and the
  browser-`Origin` refusal, all shared with REST.
- The `Host` allowlist is loopback + the bind host + `FERRET_SERVE_ALLOWED_HOSTS`; a `0.0.0.0` bind
  does not auto-allow every name.
- The response body type becomes a boxed body, because MCP streams and REST does not.
- `/sse` stays a 404 (the legacy transport); the startup lines name `/mcp` instead of listing it as
  not served.

## What is NOT covered

- **The legacy SSE transport.** StreamableHTTP replaced it; serving both would be two protocols
  claiming one connection.
- **An external session store.** One daemon is one process, so sessions are in memory.
- **MCP over WebSocket.** Not part of the transport this build targets.
- **The Firecrawl-compat shim.** Unchanged: still absent, still with a reason.

## Accountability

- **Snapshot regression**: unchanged. The ten REST captures replay through the router, which `/mcp`
  never touches.
- **Tests**: a loopback daemon that refuses an unauthenticated initialize, completes a session,
  lists the eight tools, deletes it, rejects the wrong method, and 404s `/sse`; the router test pins
  that `/mcp` is not a REST route.
- **Docs**: `serve-mcp.md`, routing/runtime/README updates, startup line.
