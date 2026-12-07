# Design — MCP over StreamableHTTP

## Delegate the protocol, own the gate

The protocol is not something to reimplement: handshakes, session headers, SSE framing and
cancellation are where a hand-rolled transport drifts. `rmcp` already serves it, and the daemon
already holds a `WebferretServer`.

What the daemon must own is the part that is *this* product's policy: who may connect. So the
connection loop intercepts `/mcp` **before** the REST router, runs `AuthContext::check`, applies a
method gate, and only then hands the request to `StreamableHttpService`.

## Why the gate is REST-shaped

An error before a session exists has no JSON-RPC channel to travel on: the client has not
initialized. A REST-shaped `{ok:false,error_reason,…}` with a 401 is the only envelope both a human
and a generic HTTP client can read.

## Why the Host list is explicit

`rmcp` refuses an unknown `Host` (DNS rebinding). The default loops back, which is correct for the
default bind. A public deployment behind a name must name it in `FERRET_SERVE_ALLOWED_HOSTS`; making
`0.0.0.0` imply "any Host" would quietly remove the defence for exactly the deployments that need it.

## Why the body type is boxed

`hyper`'s service answer must have one body type. REST responses are a single `Bytes`; MCP responses
may be a live `text/event-stream`. `BoxBody<Bytes, Infallible>` is the common type, and both sides
keep their own semantics — REST wraps its buffer, MCP hands its stream through unchanged.

## Divergence

The reference serves both StreamableHTTP and legacy SSE, and has a Firecrawl shim behind a flag.
This build serves StreamableHTTP only, and keeps `/sse` an honest 404 with a reason that names `/mcp`.
