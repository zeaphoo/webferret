# `doctor`: one line per subsystem, and what would fix it

A report of

```
{ status, exitCode, version, install_channel, checks[], fixes[] }
```

where `checks[]` is `{ name, status, fixable, detail }` and `fixes[]` is `{ check, command, action? }`.
`status` is `ok` when no check failed — `skipped` never counts — and `exitCode` follows it: `0` or `1`.

Field names are mixed case on purpose: `exitCode` is camel and `install_channel` is snake, because
that is what a caller keys on. Renaming them to match each other would be tidier and would break every
existing parser.

## The checks

| check | what it says |
|---|---|
| `data-dir` | the directory can be created and written to |
| `cache` | the store opens and reports its stats — opening applies migrations, so a successful open is the check |
| `browser` | a managed or explicit browser is on disk; `resolve` is a disk look and never downloads |
| `engines` | which transport a search uses: in-process adapters, plain HTTP plus sessions, no sidecar |
| `searxng` | `skipped`: no sidecar to install, which is the same answer the reference gives for its core backend |
| `breakers` | `skipped`: breaker state is per-process, so there is nothing on disk to report |
| `reranker` | `ok` with the configured endpoint and model, or `skipped`: no cross-encoder |
| `embeddings` | `ok` with the configured endpoint, model and width, or `skipped`: no service, and `find-similar` says `embedding_available: false` |

The last two exist so that a doctor which says nothing about a subsystem the reference has cannot be
mistaken for one that finds it healthy. They are separate rows here and one row in the reference,
because the reference's reranker *is* a model — this build has neither installed, and one row each
says which is configured.

Configured is `ok` and unconfigured is `skipped`, never `failed`: a model service being absent is the
keyless default, not a defect. The `ok` detail names the endpoint, model and width but never a key.

Every check name is either one the reference also reports or a recorded addition. A test enforces
that, so a new subsystem cannot appear without the decision being written down.

## `fixable` and `fixes` are different facts

- **`fixable`** says a command exists that could address this subsystem *at all*. It is a property of
  the subsystem, and it can be true while the subsystem is healthy.
- **`fixes`** is the list of commands for what is wrong **now**. A healthy subsystem contributes
  nothing, even when it is fixable.

The captured report is explicit about this: its browser check is `status: ok, fixable: true` and the
fixes array is empty. Reading `fixable` as "a fix is pending" would contradict both the capture and
the meaning of the field.

The invariant that does hold: **every entry in `fixes` names a check that is not `ok`, and carries a
non-empty command.** A fix for something that is fine is a command that does nothing.

## `doctor --fix`

`fixes[]` entries carry an optional `action`: the operation this build can carry out itself. It is a
**closed set** (`install_browser`, today the only member), not a shell string — a report is data, and
running its `command` field through a shell would turn a diagnostic into an execution primitive.

| invocation | what happens |
|---|---|
| `doctor` | the report, unchanged |
| `doctor --fix --dry-run` | the report plus `applied[]`, with `ran: false` and `ok: true` for each planned fix; nothing is downloaded |
| `doctor --fix` | the report plus `applied[]`, each entry `{check, command, ran, ok, detail}` |

A fix with no `action` is reported as `ran: false, ok: false` with the detail "no operation in this
build; run the command yourself" — the honest answer for a fix that is a sentence rather than an
operation. `doctor --fix` exits `1` when a fix it ran failed, even if the probe list was already
`failed`: the caller asked for a repair, not for a report.

The report shape without `--fix` is byte-identical to the captured one: `action` and `applied` are
omitted when absent.

## `install_channel`

The reference reports `npm-or-source`. This build is a Cargo binary or a checkout, and
`cargo-or-source` says what it is instead of borrowing a word from a packaging system it does not use.

## Acceptance

| pin | means |
|---|---|
| the report's field set matches the capture | `status`, `exitCode`, `version`, `install_channel`, `checks`, `fixes` |
| a working install is `ok` and exits `0` | the status arithmetic |
| the capture's own `searxng` row is `skipped` with the same detail | the one state both implementations share |
| every check name is one the reference reports or a recorded addition | no silent new subsystem |
| every fix names a non-ok check and a non-empty command | the fix rule |
| a `fixable` check with nothing wrong contributes no fix | the two facts, distinguished |
| the skipped subsystems each carry a reason | "not installed" is an answer |
| a dry run plans the fix and changes nothing | `ferret-cli/tests/offline_commands.rs::doctor_dry_run_plans_the_fix_without_running_it` |
