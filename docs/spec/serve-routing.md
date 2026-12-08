# Serve routing

One function decides what a request is, then one function decides whether it may proceed. Everything
below is pinned by the ten captured requests in `testdata/snapshots/serve/`.

## 1. The routes

| route | method | auth | what |
|---|---|---|---|
| `/health` | GET | **no** | the liveness report |
| `/v1/tools` | GET | yes | the discovery index |
| `/openapi.json`, `/v1/openapi.json` | GET | yes | the OpenAPI document |
| `/v1/{tool}` | POST | yes | one of the served tools |
| `/` | any | — | `404` with `{"error":"Not found"}` |
| anything else | any | — | `404` with the standard envelope |

`/health` is the exception to the auth rule, and deliberately: a liveness probe that needs a token is
a probe that fails when the problem is the token.

The query string is not part of the path. Neither is a fragment.

## 2. Refused routes

Two paths are **not served by this router**, and they are refused *before* authentication:

* `/sse` — the legacy SSE transport; MCP over HTTP is `/mcp` (StreamableHTTP, see `serve-mcp.md`)
* `/compat/firecrawl` (and anything beneath it) — **reserved**, not planned. It exists so another
  product's integrations can migrate to this daemon by changing a base URL; agents do not need it,
  because they use the CLI, MCP or REST directly. The trigger and the scope are recorded in
  `openspec/config.yaml`; until then this stays a documented 404.

Each answers the standard `404 not_found` envelope, and each is printed at startup with its reason.

`/mcp` never reaches this function: the daemon's connection loop hands it to the MCP transport before
the router is consulted, and that transport applies its own gate first (`serve-mcp.md`). A REST
router that classified `/mcp` would be answering the wrong protocol.

## 3. The order of checks

For a served route: **method, then auth, then body.** Three consequences, all observable:

* `GET /v1/diff` with no token is a **405** naming `POST`, not a 401. Both are true; the method is
  more useful, and a client that used the wrong verb should learn that first.
* A request with a token when none is configured is not an error — the header is ignored. The gate
  is "if a token exists, require it", not "require a token".
* Authentication happens **before any body is read**, so a 5 MB unauthenticated upload is refused
  without being read. A route that read first and authenticated second would let an unauthenticated
  caller spend the server's memory.

## 4. Method refusals

A known route with the wrong method answers `405` with the standard envelope and an `Allow` header
naming the verb it wants. The `Allow` header is not decoration: it is what a client's HTTP library
reads to retry correctly.

## 5. Tool dispatch

Once the body is read and parsed:

1. **A non-object or unparseable body** → `400 invalid_json`, `stage: parse`.
2. **A serve-mode clamp violation** → `400 invalid_input`, `stage: validate`, naming the field and
   the bound.
3. **The tool itself**, under a per-route deadline and a concurrency slot:
   * **success** → `200` with the payload as the body;
   * **a tool-level failure** → the status its machine code maps to (§6), with the envelope as the
     body and the original payload discarded, except for `search` (§7).

A concurrency slot is acquired before the body is read and released when the work **settles**, not
when a deadline fires. Releasing at the 504 would let a slow route accumulate work past its own cap,
which is the failure the cap exists to prevent.

## 6. Failure to status

Keyed on the machine code and the stage, never on the prose of a message:

| condition | status |
|---|---|
| `browser_engine_unavailable`, `search_backend_unavailable` | 503 |
| stage `fetch` **and** one of `blocked_by_challenge`, `fetch_failed`, `upstream_error`, `http_error`, `response_too_large`, or any `http_<digits>` | 502 |
| `invalid_url`, `invalid_input`, `invalid_schema`, `invalid_mode`, `missing_required_field`, `unsupported_scheme` | 400 |
| anything else | 500 |

A reason sentence containing the word "timeout" does **not** produce 504. 504 comes only from the
route deadline, and nothing else.

## 7. The `search` exception

`search` reports failure **inside a successful envelope**: `status: "failed"` next to the telemetry
that explains it. That becomes `502` whose body is the envelope **merged over** the full search
payload — `results`, `status`, `reason` and `engine_telemetry` all survive, because a caller debugging
a failed search needs the telemetry more than it needs the sentence.

`partial` and `empty` stay `200`. They are answers, not failures, and mapping them to an error status
would tell a caller to retry something that already worked.

## 8. Bodies

* `4xx`/`5xx` bodies are the error envelope: `{ok: false, error, error_reason, stage?, hint?}`. An
  absent optional is **absent**, not `null`.
* Content type is `application/json` on every response, including the bare-root 404 — its body is
  JSON, so its header says so.
* `200` bodies are the tool's own payload, unwrapped: no envelope around a success, because a client
  that succeeded should not have to check a flag to find out.

## 9. Startup

A daemon prints, to stderr (stdout belongs to a protocol, not a log): the base URL, the health URL,
the API root, the auth state in words (token required / open on loopback / unauthenticated remote),
each unserved path with its reason, and where the stdio MCP transport is.

## 10. How to check an implementation

Ten captured requests, replayed offline — the router is a function, so no port is bound:

| capture | assertion |
|---|---|
| `s01` | `/health` 200 with the report's field set |
| `s02` | `/v1/tools` 200, one row per tool, in order |
| `s03` | `/openapi.json` 200, the same path set and methods |
| `s04` | `/v1/diff` 200, body equal value for value |
| `s04b` | the CLI's string-shaped body → 400 `invalid_input`, `stage: validate` |
| `s05` | unknown `/v1/...` → 404 `not_found` with the hint |
| `s06` | `GET /v1/diff` → 405 with `Allow: POST` |
| `s07` | wrong-typed fields → 400 `invalid_input` |
| `s08` | token configured, none sent → 401 `unauthorized` |
| `s09` | `/` → 404 `{"error":"Not found"}` |

The refusal sentences are compared character for character where the same code exists in both
implementations; the one place they differ is a schema-validation message, where the reference's
validator says "must be object" and a typed parser says what type it found.
