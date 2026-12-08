# `warmup`: pay the one-time costs before the first request

Every expensive thing this build does on a cold start is **local**: opening the store applies
migrations, building the HTTP client resolves the TLS backend and the proxy, and launching the
browser reads a profile directory and starts a process. The first real request pays all of it, which
is why the first fetch after a reboot is slow and the second is not.

`ferret warmup` pays them, once, and reports which ones worked.

```
{ ok, checks: [{ name, status, detail, elapsed_ms }], elapsed_ms }
```

`status` is `ok`, `failed` or `skipped`; `ok` is true when nothing failed — `skipped` never counts,
the same rule `doctor` uses.

## The steps, in order

| step | what it does | absent means |
|---|---|---|
| `store` | opens `<dataDir>/cache.db`, which creates the directory and applies migrations | `failed`: a cache that cannot open will fail every later call |
| `http` | builds the HTTP client, which resolves the TLS backend and the proxy | `failed`: nothing can fetch |
| `browser` | resolves the managed build on disk, then launches a hardened session and closes it | `skipped`: no browser is the keyless default, not a defect |
| `models` | reports the configured embedding/reranking endpoints | `skipped`: no service configured |

The browser step is the interesting one: resolving is a disk look, but *launching* is where the
fingerprint path, the extension and the profile directory are exercised. A warmup that only checked
the file exists would report ready for a build that cannot start.

## What it deliberately does not do

- **No search, no fetch, no cache writes.** A warmup that changes what later commands answer is not a
  warmup.
- **No model service calls.** `models` reports the configured endpoints and says "not contacted": a
  warmup must not spend a caller's quota, and reachability of a metered service is the caller's
  decision, not a side effect of preparing the cache.
- **No daemon.** `ferret serve` is a separate process with its own lifetime.

## Acceptance

| pin | means |
|---|---|
| a cold data directory is created and the store opens | `warmup::tests::a_warmup_prepares_the_store_and_the_client_and_never_fails_on_an_absent_browser` |
| an absent browser is `skipped`, not `failed` | same |
| a configured service is reported and not contacted | `warmup::tests::a_configured_service_is_reported_without_being_contacted` |
| the CLI exits `0` on a machine with no browser | `ferret-cli/tests/offline_commands.rs::warmup_reports_the_local_costs_and_never_fails_on_an_absent_browser` |
