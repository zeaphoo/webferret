# Implementation plan — TLS rung and domain routing

1. **Refactor before adding**: the HTTP response handling moves into one method so the TLS rung
   produces an identical payload (PDF, bytes, extraction, 304) rather than a parallel copy.
2. **Client**: build the `ferret-tls` session from config; a build failure disables the rung with a
   warning.
3. **Ladder**: starting rung honours `on` and learned preferences; a connection failure retries once
   at TLS; observations are recorded per attempt.
4. **Table**: evidence-based writes, TTL reads, tested in memory.
5. **Docs/spec**: modes, flow, rules, boundaries.

## Risks

- **A second client per install.** One session, reused; a per-fetch client would multiply connections
  and lose its cookie jar.
- **Routing pinning a domain.** TTL, and a preference is ignored when the rung is missing.
- **Silent behavior change.** `auto`/`on` only alter a fetch after the cheap rung is blocked; the
  method is reported on the wire and the debug log says which rung started.
