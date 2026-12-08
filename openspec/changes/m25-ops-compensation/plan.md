# Implementation plan — the ops compensation verbs

1. **Config first**, because the other two are about state a config decides (browser path, endpoints).
2. **Then doctor --fix**, which reuses the browser install the config points at.
3. **Warmup last**, since it exercises all of the above.

## Risks

- **A refused edit that half-wrote.** The candidate is validated before any write, and the write is a
  rename; a failure leaves the old file.
- **A fix runner that becomes a shell.** The action set is an enum; the `command` string is never
  executed.
- **A warmup that turns into a smoke test.** No search, no model call; the spec says why.
- **A config file readable by others.** `0600` is applied before the rename.
