# Spec Delta — ops

## ADDED Requirements

### Requirement: `config --set` validates before writing

The command SHALL build a candidate document, validate it with the same loader that reads it, and
refuse to write a file that fails validation or a key the file layer would ignore.

#### Scenario: an unknown key
- **WHEN** `ferret config --set learn_routin=false` runs
- **THEN** it exits non-zero naming the key
- **AND** the config file is unchanged

#### Scenario: a value that fails validation
- **WHEN** `ferret config --set proxy_url=socks5://127.0.0.1:1080` runs
- **THEN** the edit is refused and no file is created

### Requirement: the config file is written atomically and privately

The write SHALL be a temp file in the same directory renamed over the target, with mode `0600` on
unix applied before the rename.

#### Scenario: a config holding an API key
- **WHEN** `--set rerank_api_key=…` writes the file
- **THEN** the file's mode is `0600`

### Requirement: `doctor --fix` runs typed actions only

`--fix` SHALL execute only the actions in the closed `FixAction` set, report each as
`{check, command, ran, ok, detail}`, and report a fix with no action as not run.

#### Scenario: a dry run
- **WHEN** `ferret doctor --fix --dry-run` runs
- **THEN** every planned entry has `ran: false`
- **AND** nothing is downloaded

### Requirement: `warmup` prepares locally and contacts nothing

`warmup` SHALL open the store, build the HTTP client, resolve and launch the browser when installed,
and report configured model services without contacting them.

#### Scenario: no browser installed
- **WHEN** `ferret warmup` runs on a machine with no browser
- **THEN** the browser step is `skipped` and the exit code is `0`
