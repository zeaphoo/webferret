# Design

## D1 — The handlers moved, and that was the whole change

Ten tool bodies returned `CallToolResult`. That type can only serve one surface: a REST route needs a
status code and a bare JSON body, and the process of turning a `CallToolResult` back into those is
either a text-parse of the content block (fragile, and it loses `isError`'s meaning) or a second copy
of the body (which is how two surfaces come to disagree about what a tool does).

So the bodies now return [`Reply`] — the JSON value, plus whether it is a failure — and each surface
renders that:

| | MCP | REST |
|---|---|---|
| success | a text content block | 200 + body |
| tool-level failure | an error-flagged block | the status its code maps to |
| unparseable request | protocol-level invalid-params | 400 `invalid_input`, `stage: validate` |

`is_error` is a field rather than "does the body have an `error` key" because two tools report a
failure *inside a complete document*: `research` refuses with a full empty brief so a caller's parser
keeps working, and `search` reports `status: failed` next to the telemetry that explains it. Deriving
the flag would make both contracts a lie.

The refactor is 500 lines moved and ~40 lines of wrappers, and the evidence that it changed nothing is
that the MCP surface still answers: a stdio session lists ten tools and runs a diff. That check is in
the change's tasks rather than in a test, because a test that spawns its own binary is a test that
cannot run in the same command as the rest.

## D2 — The router is a function; the socket is a wrapper

`Router::handle(method, path, headers, body) -> (status, headers, body)`. Everything the daemon does is
reachable without binding a port, which is why the ten captured requests are replayed offline. Ports
are the classic source of a suite that fails one run in fifty on a busy machine, and the entire HTTP
surface fits in a function.

`lib::serve` is the only code that knows hyper exists.

## D3 — Check order is the contract

Method before auth before body, which is the reference's order, and it is observable: an
unauthenticated `GET /v1/diff` gets a 405 that says `Allow: POST`, not a 401. Both are true; the method
is more useful. And auth runs before any body read, so a 5 MB unauthenticated upload is refused without
being read.

The one exception is `/health`, which is unauthenticated: a liveness probe that needs a token is a
liveness probe that fails when the problem is the token.

## D4 — Status is keyed on codes, never on prose

Every mapping is a `match` on an exact code or stage: 503 for a known unavailable subsystem, 502 for a
fetch-stage upstream failure (including `http_<status>`), 400 for the semantic-validation allowlist,
500 otherwise. The reference's comment is the reason and it is worth restating: a reason sentence
containing "timeout" must not become a 504, and 504 only ever comes from the route deadline.

`search` is the one tool that reports failure *in a success envelope* (`status: failed`), so it gets a
dedicated path: 502 with the envelope merged over the full search body, keeping `results`, `reason` and
`engine_telemetry`. `partial` and `empty` stay 200 — they are answers, not failures.

## D5 — The served bounds are the enforced bounds

`openapi::document()` builds each request schema from `schemars`'s view of the MCP parameter type — the
same type the MCP surface registers — and injects the clamps from `limits::CLAMP_TABLE` — the same
table the router enforces. One table, two readers. A generated SDK cannot emit a request the router
rejects, and a bound cannot be documented that is not enforced.

Two consequences worth knowing:

* `schemars` emits `$ref` + `$defs`, so the references are inlined before the clamp injection. A
  request body that is `{"$ref": "#/$defs/SearchParams"}` with no `$defs` in the document is a schema
  no client can generate from — the reference's schemas are hand-written and inline, so its generated
  document never had this problem.
* `search.query` is `string | string[]`, so its `maxItems` clamp lands on the array branch of the
  union. Putting it on the property would bound a string's "items", which is not a thing.

## D6 — A route that is not served says so twice

`/mcp`, `/sse` and `/compat/firecrawl` are 404s **and** appear in `NOT_SERVED`, which the startup lines
print. A caller who points Claude at `http://host:port/mcp` gets a 404 and a log line that says where
the MCP transport actually is. The alternative — serving something else under that path — would look
like it worked.

## D7 — The bind gate refuses rather than warns

A non-loopback bind with no token refuses to start, naming both `FERRET_API_TOKEN` and
`--allow-unauthenticated`. Nobody reads startup warnings; a daemon that discovers it is exposed by
reading an advisory is a daemon that was exposed.

Open mode keeps two defences even when the operator overrides the Host allowlist: an `Origin` header
is always refused (this API has no browser story, so no browser should be talking to it), and the Host
allowlist closes DNS rebinding on a loopback bind — an attacker's page resolves its own name to
`127.0.0.1` and the browser sends `Host: attacker.example` to a server that never asked.

## D8 — Constant-time token compare, because it costs four lines

`subtle::ConstantTimeEq` over equal-length byte slices. A `==` returns on the first differing byte. Over
loopback that is not a practical attack, and a compare that is obviously correct is worth more than the
microseconds it costs.

## D9 — No memoisation, no framework

The OpenAPI document is rebuilt per request: a few hundred kilobytes of `json!` and a handful of
requests a day. The reference memoises because its assembly reads `package.json`; this one reads
compile-time constants.

hyper rather than a framework: the router is 200 lines of matched paths and the envelopes *are* the
contract, so a framework's conventions would be something to fight rather than something to use.

## Risks

| risk | mitigation |
|---|---|
| the handlers refactor changed MCP behaviour | the ten wrappers are four lines each; a stdio session was run by hand and lists ten tools and runs a diff |
| a REST caller and an MCP caller get different answers | one handler per tool, one parameter type, two renderers |
| a served bound the router does not enforce | one clamp table, read by both; asserted in `the_served_bounds_are_the_enforced_ones` |
| a port-bound test flaking | the router is a function; nothing in the suite binds |
| an exposed daemon | the bind gate refuses, and the two open-mode defences stay on under an override |
