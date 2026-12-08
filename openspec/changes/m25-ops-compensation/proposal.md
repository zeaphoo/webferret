# Proposal — m25: the three ops verbs that were missing

## Why

Three things a user reaches for after an install were absent, and each absence had a workaround that
is worse than the command:

- **`ferret config` printed the effective configuration but could not change it.** The only way to set
  a persistent value was to find `<data dir>/config.toml` and edit TOML by hand — the editor the
  command exists to replace, with no validation before the next command fails.
- **`doctor` printed fixes but could not run them.** The report's `command` field was a sentence to
  copy into a shell, and one of those commands (`ferret browser install`) is a download.
- **Nothing prepared the cold-start costs.** The first request after a reboot paid migrations, TLS
  backend setup and a browser launch, and the caller saw only "slow".

## What Changes

- `ferret config --set KEY=VALUE` / `--unset KEY`: writes the file with the same loader that reads it
  validating the result first, refuses keys the file layer would ignore, writes atomically with
  `0600`, and reports an environment variable that will win anyway.
- `ferret doctor --fix [--dry-run]`: a closed `FixAction` set (today: install the browser), reported
  as `applied[]`; a fix with no operation says so instead of being silently skipped.
- `ferret warmup`: store, HTTP client, browser launch, and a report of configured-but-not-contacted
  model services.

## What is NOT covered

- **A general-purpose shell runner for fixes.** `fixes[].command` stays a string for humans; only
  typed actions execute.
- **A warmup that calls the network.** No search, no model request, no daemon.
- **Editing nested tables.** `--set` takes a top-level key, which is what the config has.
- **`doctor --fix` for subsystems with no operation** (engines, breakers): reported, not attempted.

## Accountability

- **Snapshot regression**: unchanged. `action` and `applied` are omitted when absent.
- **Tests**: 8 config-edit unit tests, 2 warmup tests, 3 CLI-level tests (write + reload + refusal,
  warmup on a cold directory, doctor dry run).
