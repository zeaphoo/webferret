# Design — the ops compensation verbs

## The config file is edited by the program that reads it

`config --set` builds a candidate document, applies the change, then runs it through
`Config::load_with` with an **empty environment**. Two things follow:

- a value that fails validation is refused before the file is touched, so the failure mode "the next
  command cannot start" is unreachable through this command;
- a key the file layer does not read is refused too, by reloading and comparing the effective value
  rather than by keeping a second list of keys next to the struct. The list would be the first thing
  to drift.

The environment is excluded from validation on purpose: a shell with `FERRET_PROXY_URL` set should
still be able to write a different `proxy_url` for the next run. The outcome reports the override
instead of pretending the file won.

The write is a temp file in the same directory plus a rename, with `0600` applied *before* the rename.
A config file may hold an API key; making it private after writing leaves a window where it is not.

## Fixes are typed, not executed

`doctor`'s report is data — it can come from a pipe, a log, or another machine. Running its `command`
field through a shell would turn a diagnostic into an execution primitive. So the report gains an
optional `action` from a closed enum, and `--fix` runs the enum.

A fix with no action is reported as `ran: false, ok: false` with "run the command yourself". That is
the honest answer for the subsystems this build cannot repair (engines, breakers), and it keeps the
distinction between "nothing to do" and "cannot do it".

`--dry-run` exists because the only action today is a download: an operator should be able to see the
plan without paying for it.

## Warmup is local by construction

The four steps are the four costs: store (migrations), HTTP client (TLS backend and proxy), browser
(resolve then *launch*), models (report only). Launching is included because a browser that resolves
but cannot start is exactly the state warmup should find.

Nothing contacts a network service: `models` names the configured endpoints and says "not contacted",
because a warmup that spends a caller's quota is a bill, and reachability of a metered service is the
caller's decision. That is also why there is no search here — `verify` is the smoke test, and it says
so.
