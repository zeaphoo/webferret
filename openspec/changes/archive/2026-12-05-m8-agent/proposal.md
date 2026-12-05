# m8-agent

## Why

`agent` is the last of the reference's ten tools, and the only one whose whole point is a language
model. Its ladder is: a configured LLM provider, then the MCP client's own sampling, then a local
model tier, then a deterministic listing of what was gathered. This build has the last rung.

The temptation is to call that a stub. It is not: it is the reference's own rung, and it is what the
reference returns for any MCP client that does not offer sampling — which is most of them. What has
to be avoided is not the absence of a model but the *impersonation* of one. So the response says
`sampling_supported: false`, the result opens with the reference's own `## Results:` heading, and a
`schema` request is refused in the open rather than answered with something that is not a schema.

Two things this change also found and fixed, both older than it:

* **The agent's ranking is not search's ranking, and search's measures are not the reference's.**
  `agent/rank.ts` applies the reference's `domainQualityScore` and `lexicalAlignment`, which are
  specific registry-driven multipliers. This port had approximate same-purpose functions used for
  an off-query guard. Both now exist, named after what they do, and neither is quietly the other.
* **`FERRET_FETCH_ALLOW_PRIVATE` was named in a refusal hint and read by nothing.** `agent` is the
  first caller that has to pass the policy through, so the knob became real.

## What changes

- **`crates/ferret-agent`** — planner (the reference's keyword fallback), relevance pre-filter,
  executor (search → merge on URL → re-rank → fetch within budget), the agent's own rank hook, the
  fallback synthesis, evidence, and the response envelope.
- **Shared code moved to `ferret-search`** — `highlights`, `evidence` and `dedup` were living inside
  `ferret-research` because research was the first tool to need them. The reference shares all three
  between `search`, `research` and `agent`; now so does this port, with the ports' tests moving
  intact.
- **`ferret-config`** — `fetch_allow_private` (`FERRET_FETCH_ALLOW_PRIVATE`, default off).
- **`ferret-core`** — the tenth tool's generated types, an `AgentStepAction` enum, and a corrected
  `evidence[].score` type.
- **`ferret-mcp` / `ferret-cli`** — the `agent` tool and `ferret agent`; the tool catalogue now
  lists ten, and the test that pinned nine now pins ten.
- **Contract** — `agent` in the derivation, 7 captures, 126 → 133 files of shape parity, and two
  generator defects fixed (see `design.md` D7/D8).

## Explicitly not covered

- **LLM synthesis, host sampling, and the local model tier.** No client, no key, no local endpoint.
  The fallback is the reference's own and is named as such in the response.
- **`schema` extraction** — the shared grid matcher behind `extract --mode schema` is not ported,
  which is why that mode already answers "not implemented". The agent inherits that and says so in
  `warning`.
- **`citation_format` other than `numbered`**, and **`stream` progress notifications** — both
  refused/accepted-and-named rather than silently rendered as something else.
- **The cross-encoder reranker**, and therefore the post-fetch relevance filter. The reference only
  filters when a reranker is configured; same condition, same result.

## What parity means here

Shape parity, 133 files, and value parity for everything the agent decides before or after the
network: two refusal sentences, four plan steps, the partial-failure warning, and the stand-in
sentence for a run where every fetch failed. Source lists are not compared and cannot be — the two
implementations do not see the same web, and this host's engines answer `agent` with location spam
(see the captures: `justfit.app`, a forumnailsgilbert appointment page).
