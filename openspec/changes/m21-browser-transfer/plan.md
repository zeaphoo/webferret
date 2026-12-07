# Implementation plan — transfer actions and session write-back

1. **Wire types first**, so the optional `download` field is additive and the enum's names are pinned.
2. **Execution** with one `Capture` return type: an action produces nothing, a screenshot, or a file.
3. **Write-back** as a small, atomic file operation, called only after a successful authenticated read.
4. **Docs/spec** naming the three boundaries: pointer drags, streaming, and automatic persistence.

## Risks

- **Returning the wrong file.** A per-action directory, cleaned afterwards.
- **A session silently rewritten.** Opt-in, owner-only, atomic.
- **A browser left allowing downloads.** The policy is restored after every download action.
