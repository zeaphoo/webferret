# The error envelope

Every non-2xx response carries one shape:

```json
{ "ok": false, "error": "<what happened>", "error_reason": "<machine code>",
  "stage": "<where>", "hint": "<what to do>" }
```

`error` is prose and free to be reworded. `error_reason` is the machine code, `stage` is where it
happened, and `hint` is absent rather than null when there is nothing to suggest — a client branches on
`error_reason` and `stage`, never on the sentence.

Note the inversion against the MCP surface: there `error` holds the *code* and `error_reason` the prose.
Both are the reference's conventions, and a client written for one is not written for the other.

## Status is keyed on codes, never on prose

A reason sentence containing "timeout" must not become a 504, and 504 comes only from the route
deadline. Every mapping here is a `match` on an exact code or an exact stage; a substring scan over free
text is how an error vocabulary turns into a guessing game.

| status | class |
|---|---|
| 400 | the caller's input: unparseable body, a failed schema check, a serve-mode clamp, a URL that is not fetchable |
| 401 | a token is configured and this request did not present it |
| 403 | the request itself is refused: foreign `Host`, or any `Origin` |
| 404 | no such route |
| 405 | wrong method, with `Allow` naming the right one |
| 413 | body over the route's cap |
| 429 | too many in-flight requests, with `Retry-After` |
| 500 | everything else |
| 502 | the upstream answered badly: a challenge, an error status, too large, a fetch that failed |
| 503 | a subsystem this host does not have: browser tier, TLS tier, model |
| 504 | the route deadline |

Two of these derive from the code **enum** rather than from a list here:

- **503 is exactly the machine-failure class** — the codes that mean "this host cannot do it", which
  `ferret-core` already names as one predicate (`is_machine_failure`) for its own caching rule. A
  subsystem that gains a new failure code gains its status by being in that class, not by being added to
  a second list.
- **400 for a URL that cannot be fetched, and 502 for a page failure at the fetch stage**, come from
  the same source: the code's own class. One code is added explicitly: the tool-level "the fetch did not
  complete" (`fetch_failed`) is a 502, and it is deliberately *not* part of the page-failure class,
  because that class also decides what may be cached — and caching a failed fetch would make a fixed
  site look broken for a whole TTL.

The code string is turned back into the enum through the enum's own serialisation, so the wire names
have one definition. Writing them out again in a `&[&str]` table is how this file previously mapped
`browser_engine_unavailable` — a name **nothing in this build produces** — to 503, while the code this
build actually emits, `browser_unavailable`, fell through to 500.

## Special cases

- **A clamp violation** is 400 with its own sentence, because the bound is serve-mode policy rather
  than the tool's default, and a caller needs to know which of the two it hit.
- **`search` reports `ok: true` with a `status`.** A `failed` search is a 502 — and the envelope is
  merged **over** the full response, so the caller keeps `results`, `reason` and the telemetry that
  explain the failure. `partial` and `empty` stay 200: they are answers.
- **A wrong method** names the right one in `Allow`.
- **A 429** carries `Retry-After: 5`.
- **A tool failure** keeps the code, the stage and the hint; the sentence is the tool's own.

## Acceptance

| pin | means |
|---|---|
| the envelope has exactly `ok`/`error`/`error_reason` and only the optional keys that apply | the shape, and absent-not-null |
| a sentence containing "timeout" does not become a 504 | keying on codes |
| `browser_unavailable`, `auth_unavailable` and the other machine failures are 503 | the class, not a list |
| `invalid_url` is 400; a page failure at the fetch stage is 502 | the other two classes |
| a `failed` search is a 502 that keeps its body | the merge |
| `partial` and `empty` are 200 | an answer is not a failure |
| a wrong method says which one it wanted | `Allow` |
