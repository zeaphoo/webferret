# `verify`: one smoke check per capability

Five lines, one per capability, and the verdict is in the exit code: `0` when nothing hard-failed,
`1` otherwise. Each line is `{capability, status, detail}` with `status` one of `pass`, `fail`,
`skipped`.

The order is fixed and is the reference's: `search`, `fetch`, `extract`, `synthesis`, `mcp-wiring`.
A reader comparing two runs compares the same rows in the same order.

## `skipped` counts as passing

A capability this build **does not have** is not a broken install. `synthesis` is the case that
matters: there is no model in this build, so there is nothing to probe and nothing to fix, and a
`fail` would send an operator looking for a key for a feature that does not exist. The detail says
why, and the count of hard failures — failures only — is what decides the exit code.

The same reasoning applies to `mcp-wiring` with no MCP client installed at all: `skipped`, not
`fail`, because nothing is misconfigured.

## The five probes

| capability | probe | pass when |
|---|---|---|
| `search` | one live query, `"reciprocal rank fusion"` | at least one result |
| `fetch` | `https://example.com/` | the body is non-empty |
| `extract` | metadata mode over the HTML the fetch already retrieved | metadata mode returns a document |
| `synthesis` | none | — always `skipped` |
| `mcp-wiring` | the same client probe `status` uses | every detected client has an entry |

Details that follow from the probes:

- **The fetch target is `example.com`** because it is the page least likely to change: one paragraph,
  no challenge, no JavaScript. A verification whose failure mode is "the site was redesigned" is not
  a verification.
- **`extract` reuses the fetched HTML** rather than fetching a second time: extraction reads markup,
  not markdown, so a second fetch would test the network twice and extraction once.
- When the fetch produced no raw HTML, `extract` is `skipped` with that reason — not `fail`, since the
  probe had nothing to read.
- A `fail` detail names the failing thing and what to do: the search detail carries the status and
  the reason code from the response, because "0 results" alone does not say whether the engines were
  blocked or simply had nothing.
- A machine code goes into the detail as it is written on the wire, obtained from the same
  serialisation the response uses. A hand-written name table beside a generated enum is a second
  place for the two to disagree.

## `mcp-wiring`

One line per client, rolled up into one capability:

| situation | capability status |
|---|---|
| no client detected at all | `skipped` |
| every detected client has an entry | `pass` |
| any detected client is missing an entry | `fail`, naming each client and its reason |

A client whose configuration lives in its own state, with nothing to read, is `skipped` in its row
and does not fail the roll-up: there is no file to inspect, and guessing would be worse than saying
so. Its `configPath` is absent rather than a placeholder string.

This build has no `init` command, so a missing entry's detail says to add the entry **by hand**, and
names the entry. Telling a caller to run a command that does not exist is worse than telling them
nothing.

## Acceptance

| pin | means |
|---|---|
| the report's field set matches the capture exactly | `status`, `capabilities`, `mcpWiringResults`, `allPassed`, `hardFailureCount` |
| the five capability names and their order match | the fixed list |
| `skipped` never increments the hard-failure count | the arithmetic |
| a report with one `skipped` and one `pass` is `ok` and `allPassed` | the exit code |
| `mcp-wiring` rolls up: all pass → `pass`, any fail → `fail`, none detected → `skipped` | the roll-up |
| a client with nothing to read is `skipped` and has no `configPath` | the Claude Code case |
| a failing roll-up names "not implemented", not a command to run | no `init` here |
