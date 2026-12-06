# `health`: the daemon's own liveness probe

Five fields, and every one is a **state**, not a boolean:

```
{ status: healthy|degraded|down, searxng: …, browsers: …, cache: …, uptime_seconds }
```

A boolean would have to be read as "is it up", and "up" is exactly the question three different
failures answer differently.

## The states

| field | values | this build emits |
|---|---|---|
| `status` | `healthy`, `degraded`, `down` | `healthy`, `degraded` |
| `searxng` | `active`, `unavailable`, `not_initialized`, `not_configured` | `not_configured` |
| `browsers` | `ready`, `not_initialized`, `not_installed` | all three |
| `cache` | `active`, `not_initialized` | `active` |

`down` is a state the *client* reports when it cannot reach a daemon at all: a process that answers
`/health` is, by definition, not down, and saying otherwise would make the field about the caller's
network rather than the daemon.

## `searxng: not_configured`

There is no sidecar and no plan for one — this build's engines are in-process adapters. The reference
reports `not_configured` for exactly this configuration, so the value is its own rather than a
placeholder. Because the reference's status rule keys on the sidecar, health here derives from the
browser and the cache instead, which is what its own comment says a default daemon does.

## `browsers`, and why three states

| probe | `browsers` | `status` |
|---|---|---|
| a browser is on disk | `ready` | `healthy` |
| no browser on disk | `not_installed` | `healthy` |
| the caller cannot say | `not_initialized` | `degraded` |

- `not_installed` is **healthy**: a browser installs on first use, and every search that needs no
  rendering works without one. Reporting a fresh checkout as unhealthy would teach an operator to
  ignore the field.
- `not_initialized` is **degraded**: something in the daemon's own startup did not build the browser
  manager. That is not a missing optional component, it is a daemon that cannot render at all.
- The distinction exists because of a real bug in the reference: a pool object that existed from
  startup whether or not an engine was on disk, so "the pool is there" was reported as `ready` on
  machines that could not render anything. Two states, because "present" and "usable" are two facts.

The probe never downloads. `resolve` looks at what is on disk and honours `FERRET_BROWSER_PATH`; a
health probe that installed a browser would be a probe with a 198 MB side effect.

## Reading a daemon's report

The client parses a report **by hand, against the closed state sets**. A report saying
`status: "vibing"` is not a report this build can repeat, so it is a parse failure — returned as a
health failure, because the one thing that must not happen is a daemon's typo becoming a green status
bar.

`uptime_seconds` must be a number; everything else must be one of its states.

A daemon that is **not there** is a report, not an error: `{status: "down", error}` and exit code `1`.
"The daemon is not running" is the most common answer this command gets, and it has to be
machine-readable rather than a panic.

## Acceptance

| pin | means |
|---|---|
| a missing browser is `not_installed` and `healthy` | the install-on-use rule |
| an installed browser is `ready` | the ready path |
| an unknown browser state is `not_initialized` and `degraded` | the startup-bug case |
| every state the probe emits parses back | the two lists cannot drift |
| a report with an unknown state does not parse | closed sets |
| a report with a non-numeric uptime does not parse | the type |
| a refused connection is a `down` report, not an error | the most common answer |
| a non-2xx answer is `down` with the status | the daemon answered, badly |
