## Why

The first live degradation parity run agreed on 7 of 19 fixtures, and eight of the
twelve disagreements share one shape: the reference returns results and this port's
off-query guard empties its set. The guard is right — it was handed unrelated pages.
The cause is that this port asks engines as a bare HTTP client while the reference
maintains a browser-shaped session with a warm-up visit.

`live-parity-analysis.md` records the evidence and corrects an earlier conclusion:
a browser unsticks `fetch`, but for `search` the mechanism is TLS/HTTP2
impersonation plus session continuity. This change builds that second mechanism.

## What Changes

- Add a browser-shaped transport to the engine lane: a pinned TLS/HTTP2 profile, a
  per-engine cookie jar, and one warm-up visit per engine per process.
- Route every engine adapter through it, keeping the plain HTTP client as a
  fallback for platforms where the impersonating transport cannot build.
- Surface which transport served a query in `engine_telemetry`, so a degraded
  engine is visible rather than merely slow.
- Re-run degradation parity and record the movement.

## Capabilities

### New Capabilities

- `search/engine-sessions` — outbound identity for the engine lane: profile
  pinning, per-engine session isolation, warm-up, and honest degraded fallback.

### Modified Capabilities

None. `search/orchestration` already requires per-engine telemetry; this change
adds a field's worth of detail to it rather than changing a requirement.

## Impact

- **New dependency**: `wreq` plus `wreq-util` (browser profiles). Both are Rust,
  no native toolchain beyond what is already built.
- **Mirrors**: `src/fetch/tls-session.ts` (`EngineSession`) and the per-engine
  sessions in `src/search/engines/{bing,duckduckgo}.ts`.
- **Parity layer owned**: degradation parity. The acceptance number is the one the
  previous change measured against: 7/19 → at least 15/19.
- **Not covered**: the fetch ladder's TLS rung (still declared, still unimplemented
  — `fetch` uses a browser, measured), per-engine proxies, and residential egress.
