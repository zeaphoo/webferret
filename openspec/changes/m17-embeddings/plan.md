# Implementation plan — the opt-in semantic layer

1. **Arithmetic first** (`ferret_core::vector`): the whole vector database is one pure function, so
   it is pinned before anything stores bytes.
2. **Storage** (`ferret_store::vectors`): the table and its four width/hash checks, tested in memory.
3. **Service** (`ferret-embed`): client contract against a loopback server, then backfill.
4. **Consumers**: CLI, then `find-similar`, then `cache`, then the orchestrator.
5. **Docs/spec**: the contract and the divergences.

## Risks

- **Mixing vector spaces.** The provenance id and the width checks; a row that disagrees is skipped.
- **A silent quality difference.** Every absent or failed leg says so in the payload or a warning.
- **Paying for embeddings on every search.** `context_rank` is opt-in; the other two legs only run
  when asked.
- **A stale vector outliving its text.** The content hash decides what is current.
