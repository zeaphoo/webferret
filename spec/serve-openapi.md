# The discovery documents

A client should be able to learn the whole HTTP API from two GETs: `/v1/tools` for the list of tools,
`/openapi.json` for the schemas. Both are unauthenticated in the sense that they are *callable* once
the request gate passes; both are behind that gate like everything else.

## 1. `/v1/tools`

```json
[ { "name": "search", "description": "…", "endpoint": "/v1/search" }, … ]
```

* One row per served tool, **in the served order**.
* `name` is the tool's own name, and for the tool whose name is hyphenated in the CLI the API uses
  the underscore form (`find_similar`) — the endpoint is built from the same string, so
  `/v1/find_similar`.
* `description` is a one-line summary: the first sentence of the tool's longer description, with no
  trailing status discussion.
* The array is the only thing the document contains. It is not wrapped in an object, because a
  client that wants the list should not have to know a key name to get it.

## 2. `/openapi.json`

OpenAPI 3.1. Same body at `/v1/openapi.json` — the alias exists because both spellings are in use in
the wild, and a client that guesses wrong should not get a 404.

### Top-level keys

`openapi`, `info`, `servers`, `components`, `security`, `paths`. Exactly those six.

| key | value |
|---|---|
| `openapi` | `"3.1.0"` |
| `info.title` | the product's name plus `REST API` |
| `info.version` | the build's version |
| `info.description` | what the API is, which tools it exposes, and — stated plainly — that no language model is involved |
| `servers` | one entry: `{url: "/", description: …}`, meaning "this instance" |
| `security` | `[{}, {bearerAuth: []}]` — the empty object first, because the token is optional |

### Paths

One `POST /v1/{tool}` per served tool, plus three GETs:

* `GET /v1/tools`
* `GET /openapi.json`
* `GET /v1/openapi.json`

Each tool operation carries `operationId` (the tool name), `summary`, `description`, `security`,
`requestBody` and `responses`. `security` is the same optional pair on every operation, including the
GETs: the gate applies to them too, and a document that said otherwise would generate a client that
fails on a token-protected deployment.

### Responses

Every operation documents `200` plus this **exact** set of error statuses:

```
400 401 403 404 405 413 429 500 501 502 503 504
```

Each error response points at the same `ErrorEnvelope` schema. The status list is closed and
enumerated rather than described in prose, because a generated client turns it into an error enum —
a client that knows only `400` and `500` will throw on the first `504`.

`200` carries a schema for the tool's documented top-level fields, with `additionalProperties: true`
beneath. The schema names what a caller can rely on; it does not forbid a payload from growing a
field, because a client that breaks when a server adds a field is a client that breaks on every
improvement.

### The error envelope schema

```json
{ "type": "object",
  "properties": { "ok": {"type":"boolean","enum":[false]},
                  "error": {"type":"string"},
                  "error_reason": {"type":"string"},
                  "stage": {"type":"string"},
                  "hint": {"type":"string"} },
  "required": ["ok", "error", "error_reason"] }
```

`ok` is pinned to `false` by an enum with one value: an error envelope whose `ok` could be `true` is
not an error envelope.

## 3. Request schemas are the types the server actually uses

The rule, and the only one in this document that affects correctness rather than shape: **a served
request schema cannot promise a request the server would reject,** and cannot omit a bound the server
enforces.

So each request body schema is generated from the same parameter type the MCP surface registers, with
the serve-mode bounds injected from the same table the router enforces. Two consequences:

* **`$ref` must be inlined.** A generated schema may be `{"$ref": "#/$defs/SearchParams"}` with the
  definitions in a sibling `$defs`. A request body that is only a pointer is a schema a client cannot
  generate a request from — the document must contain the object.
* **A union bound goes on the union's arm.** A field declared `string | string[]` compiles to an
  `anyOf`; a maximum item count belongs on the array branch. Setting it on the property bounds a
  string's "items", which is not a thing.

## 4. What is deliberately not documented

* **`/health`.** It is served, unauthenticated, and deliberately absent from the API document: it is
  an operator probe, not part of the tool API, and a generated client has no use for it.
* **`/mcp`, `/sse`, `/compat/firecrawl`.** Not served. Documenting a route as absent would still put
  the path in the document; a 404 at the route plus a line at startup says it better.
* **Response schemas for fields only one mode produces.** The documented field list is the union of
  what the tool's shapes carry, not a per-`mode` projection. A `oneOf` per mode would be more
  precise and would break every client the first time a mode is added.

## 5. Built per request, not cached

The document is a few hundred kilobytes of construction. It is rebuilt on each GET rather than
memoised: a handful of requests a day does not need a cache, and a cached document is one more thing
that can disagree with the router after a config change.

The one thing that *must* not drift — the bounds — is prevented structurally by reading the same
table, not by remembering to regenerate.

## 6. How to check an implementation

* `GET /v1/tools` returns one row per served tool, in order, each with `name`, `description` and
  `endpoint`, with `endpoint == "/v1/" + name`.
* `GET /openapi.json` and `GET /v1/openapi.json` return identical bodies.
* The path set equals `{"/v1/{tool}" for each tool} ∪ {"/v1/tools", "/openapi.json",
  "/v1/openapi.json"}`, and each tool path has `post` and no other method.
* Every tool operation's `responses` contains `200` and all twelve error codes.
* `components.schemas.ErrorEnvelope.required` is `["ok", "error", "error_reason"]`.
* Each path's `security` is `[{}, {"bearerAuth": []}]`.
* For every bound in the enforced table, the request schema carries the same number (and for a
  union-typed field, on the array branch).
