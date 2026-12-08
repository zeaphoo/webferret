# Tasks — the ops compensation verbs

## 1. `config --set`

- [x] 1.1 `ferret-config::edit` — candidate validation, unknown-key refusal by reload, atomic `0600`
      write, environment-override notes. — 8 unit tests
- [x] 1.2 `config_file_path` shared by the reader and the writer.
- [x] 1.3 CLI flags and output; a CLI test that writes, reloads, and refuses a typo.

## 2. `doctor --fix`

- [x] 2.1 `FixAction` (closed set) and an optional `action` on `Fix`, omitted when absent.
- [x] 2.2 `--fix` / `--dry-run` and `applied[]`; exit `1` when a fix that ran failed.
- [x] 2.3 Spec: fixes are typed; a fix without an operation says so.

## 3. `warmup`

- [x] 3.1 `ferret-ops::warmup` — store, http, browser launch, models reported only.
- [x] 3.2 CLI, human and JSON output, exit code from `ok`.
- [x] 3.3 Spec, README example, ledger notes.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean, fmt clean.
