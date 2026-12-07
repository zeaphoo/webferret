# Implementation plan — browser interaction

1. **Types first**: the action enum is the request contract and `ActionResult` the response, so both
   are pinned (including serde shape and schemars) before anything drives a browser.
2. **Action executor**: pure helpers (clamps, budgets, type names) are tested; the DOM side is
   exercised by the ignored browser test.
3. **Session + fetch wiring**: actions between settle and read; the DOM-needing rule lives on
   `FetchRequest` so the tier, the cache read and the store write all read one predicate.
4. **Auth**: parse strictly, install via CDP, and keep the two failure classes apart.
5. **Docs/spec + openapi**: the contract, the refusals and the divergence.

## Risks

- **A silent half-run.** Every action gets a result entry; a failed capture leaves no `screenshot`
  and says so in the log.
- **Credentials leaking into the cache.** Authenticated reads are never stored.
- **A login wall read as a page property.** `use_auth` misconfiguration is a machine failure, so it
  never settles a cached "unreadable" verdict.
- **A hung selector.** Polling with a budget, not one blocking call.
