# `serve`: the socket layer

The router is a function — method, path, headers, body in; status, headers, body out — and this module
is the only code that knows about sockets. That split is what lets the snapshot suite replay captured
requests offline instead of on a bound port, and it is the reason a test can assert an answer without
waiting for a port to open.

## What this layer does

1. **Binds**, and returns the address it actually got — so a caller printing the URL and a test
   connecting to it both see the port the kernel chose when `0` was requested.
2. **Accepts**, one task per connection, HTTP/1.1.
3. **Translates** an incoming request into the router's vocabulary: method string, path *with* query,
   headers flattened to owned strings, and the body read under a cap.
4. **Caps the body** by route, before reading it (see [`serve-openapi.md`](serve-openapi.md) and
   `limits`). A body over the cap is a `413`; a body that cannot be read at all is the same `400`
   an unparseable one gets, because from the caller's side the request never arrived.
5. **Translates back**: status, content type, any stored headers, body bytes.

## Two deliberate behaviours

**A header that is not valid text is treated as absent.** Flattening a request means converting each
header value to a `&str`; a value with invalid bytes yields nothing rather than a guess. The direction
of that failure is the safe one: a malformed `Authorization` header becomes "no token" and the request
is refused, rather than becoming a token that happens to match something.

**A response this layer cannot build is a `500`, not a `200`.** Constructing the HTTP response can
fail — an invalid status or a header value containing a newline. The fallback is a JSON `500` with a
logged error. A `200` with an empty-ish body and no content type is the worst possible answer: it says
the tool ran and produced nothing.

## Health

`GET /health` needs two inputs that differ per caller: the daemon has a start instant and a browser
directory; a test has neither. The route takes a **probe**, injected:

- [`DaemonHealth`] records the start instant, so `uptime_seconds` is real, and reads browser presence
  from disk.
- A test supplies a fixed report.

The probe is a trait with one method returning the report or an `HttpError`, so a probe that fails
produces the same error envelope as any other route rather than a half-filled report.

## What this build serves, and what it does not

REST at `/v1/{tool}`, MCP over StreamableHTTP at `/mcp`, and MCP over stdio via `ferret mcp`. The
connection loop routes `/mcp` to the protocol service before the REST router, so the two cannot
disagree about a path. `/sse` (the legacy transport) and `/compat/firecrawl` are 404s with documented
reasons, printed at startup.

The response body is a boxed body rather than a single buffer, because the MCP transport streams
`text/event-stream`; a REST response is one buffer boxed into the same type.

## Acceptance

| pin | means |
|---|---|
| a serve started on port 0 reports the port it got | the address comes from the listener |
| a request body over the route's cap is `413` | the cap is applied before reading |
| a body that cannot be read is a `400`, like an unparseable one | no third failure shape |
| a malformed header is read as absent | the safe direction |
| a response that cannot be built is a JSON `500` | not a silent `200` |
| a fixed health probe drives `/health` | the injection point |
| dropping the handle stops accepting | the accept task is aborted |
