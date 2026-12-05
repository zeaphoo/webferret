# Tasks

## 1. Evidence first

- [x] 1.1 Ten requests captured in `m9-ops-verbs`, before any of this was written
      (`parity/golden/serve/`): `/health`, `/v1/tools`, `/openapi.json`, a `/v1/diff` round trip, the
      CLI shape sent to the REST route, an unknown path, a wrong method, an invalid body, a missing
      bearer token, and the bare root
- [x] 1.2 The captures recorded `Allow: POST` on the 405 and the full 13-status error list per route —
      neither of which would have been guessed

## 2. The refactor that made it possible

- [x] 2.1 Ten tool bodies moved from `#[tool]` methods into `ferret_mcp::handlers`, returning `Reply`
      (a value plus "is this a failure") — D1
- [x] 2.2 The `#[tool]` methods became four-line wrappers over `render()`
- [x] 2.3 `call_tool_json(name, body)` deserialises into the same `*Params` type MCP registers and
      dispatches, so REST cannot accept a shape MCP would reject
- [x] 2.4 `is_error` is a field, not "does the body contain `error`": `research` and `search` both
      report a failure inside a complete document
- [x] 2.5 MCP still works: a stdio session lists ten tools and runs a diff

## 3. The daemon

- [x] 3.1 `auth`: bind gate, request gate, constant-time compare, loopback/family/Host rules
      — `a_token_is_required_when_one_is_configured`,
      `open_mode_rejects_a_foreign_host_and_any_origin`,
      `a_remote_bind_with_the_override_still_rejects_a_browser_origin`,
      `the_bind_gate_refuses_a_remote_bind_with_no_token`
- [x] 3.2 `errors`: the envelope, the status tables, the search-failed merge
      — `a_sentence_containing_timeout_does_not_become_a_504`, `the_status_tables_are_exact`,
      `a_failed_search_is_a_502_that_keeps_its_body`
- [x] 3.3 `limits`: body caps, route deadlines, concurrency slots that release on settle, the clamp
      table — `the_slot_cap_is_a_cap_and_dropping_releases`,
      `the_clamp_table_bites_only_in_the_direction_it_names`
- [x] 3.4 `openapi`: two documents built from the MCP parameter types and the clamp table
      — `the_served_bounds_are_the_enforced_ones`, `the_request_schemas_are_the_registered_parameter_types`
- [x] 3.5 `router`: method → auth → body, in that order, as a pure function
- [x] 3.6 `lib`: the only code that knows about hyper; `Serving` stops accepting when dropped
- [x] 3.7 `ferret serve --port --host --allow-unauthenticated`; startup lines name what is not served

## 4. Two things the document got wrong before a client did

- [x] 4.1 `schemars` emits `$ref` + `$defs`, so the request bodies were a pointer at a definition the
      document did not contain — every `$ref` is now inlined before the clamps are injected (D5)
- [x] 4.2 `search.query` is `string | string[]`, so the `maxItems: 10` clamp first landed on the
      property instead of the array branch of the union

## 5. Close-out

- [x] 5.1 `serve_parity.rs`: 10 captures replayed with **no port bound**, 5 documented differences
      asserted to be exactly the ones skipped, and the count of captures asserted
- [x] 5.2 A live daemon: `/health`, `/v1/tools`, a `/v1/diff` round trip whose body matches the
      capture, 404, and a 405 with `Allow: POST`
- [x] 5.3 `cargo test --workspace` — 622 tests
- [x] 5.4 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets` — 0
- [x] 5.5 `cargo run -q -p ferret-parity -- check` — 133 files
- [x] 5.6 `openspec validate --all`

## Outcome

`ferret serve` is the tenth surface and the last one the reference has that this build can reach.

The change is mostly a refactor: 500 lines of tool bodies moved so that two transports can call them.
The alternative was a second implementation of ten tools, which is how the same request comes to mean
two things depending on which port it arrived at — and the parity suite would then have been comparing
this build's REST copy against the reference instead of against this build's own MCP surface.

Replaying the captures offline was only possible because the router is a function. Ten captured
requests, no port, no flake — and the diff body matches value for value, which is the one assertion
here that is about output rather than about envelopes.

Not served, and said twice: `/mcp`, `/sse`, `/compat/firecrawl`. The MCP transport is stdio in this
build, and the startup lines say where it is.
