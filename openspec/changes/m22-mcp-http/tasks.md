# Tasks — MCP over StreamableHTTP

## 1. Transport

- [x] 1.1 Enable `rmcp`'s streamable HTTP server feature; build one service per daemon.
- [x] 1.2 Intercept `/mcp` in the connection loop; auth gate, method gate, then delegate.
- [x] 1.3 Boxed response bodies so REST and MCP share a connection type.
- [x] 1.4 Host allowlist from bind host + `FERRET_SERVE_ALLOWED_HOSTS`.

## 2. Surface

- [x] 2.1 Router: `/mcp` is not a REST route; `/sse` reason names `/mcp`.
- [x] 2.2 Startup line names the HTTP MCP endpoint.

## 3. Tests + docs

- [x] 3.1 `tests/mcp_http.rs`: 401, initialize, session id, tools/list, delete, 405, `/sse` 404.
- [x] 3.2 `docs/spec/serve-mcp.md`, routing/runtime/README updates, ledger entry.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean.
