# Implementation plan — stealth hardening

1. **Fingerprint module first**: pure helpers (UA, platform, args, script, renderer check) are
   testable without a browser, so the layers are pinned before a session uses them.
2. **Session**: hardened launch, overrides before the first request, post-render check.
3. **Policy**: one `harden()` decision shared by the ladder and the request flag, tested as a matrix.
4. **Mode wiring**: `mode=stealth` starts cheap, skips the cache, and escalates hardened.
5. **Docs/spec**: the layers, the modes, and the gaps that remain.

## Risks

- **Coherence regressions.** Platform and UA are compiled from the same target; a test asserts they
  agree.
- **A hardening that silently did not take.** The WebGL renderer is read and logged.
- **Over-paying.** `auto` hardens only a challenge escalation; `mode=stealth` starts with a static
  read.
- **Over-claiming.** The docs name the driver-level CDP leak as not covered.
