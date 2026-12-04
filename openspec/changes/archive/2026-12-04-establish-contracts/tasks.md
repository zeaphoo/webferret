## 1. Workspace and crate skeleton

- [x] 1.1 Create the Cargo workspace at `webferret/Cargo.toml` with
  `members = ["crates/*", "xtask"]`, `resolver = "3"`, `edition = "2024"`, and a
  `[workspace.dependencies]` block pinning `serde`, `serde_json`, `schemars`,
  `thiserror`, `anyhow`. Verify: `cargo metadata --no-deps --format-version 1`
  lists the workspace members and exits 0.

- [x] 1.2 Add `crates/ferret-core` with `lib.rs` and modules `types`, `error`,
  `enums`. Verify: `cargo check -p ferret-core` exits 0.

- [x] 1.3 Resolve the `schemars` pin against what `rmcp` 3.12 depends on and
  record the resolved version in the workspace manifest comment. Verify:
  `cargo tree -p ferret-core -i schemars` shows exactly one major version, and
  the version matches `rmcp`'s requirement.

## 2. Contract types

- [x] 2.1 Generate the initial `types.rs` skeleton from `contracts/fields.json`
  with a one-off script under `xtask/parity/src/bin/gen_types.rs`, emitting one
  struct per top-level tool payload plus nested structs, with `Option<T>` +
  `#[serde(skip_serializing_if = "Option::is_none")]` for every path whose
  presence is below 100%. Verify: the generated file compiles
  (`cargo check -p ferret-core`) and contains a struct for every tool that
  appears in `contracts/fields.json`.

- [x] 2.2 Hand-correct the generated types: apply the numeric domains from
  `design.md` D6 (`u64` for `*_ms`, `u16` for `http_status`, `f64` for scores,
  `u64` for `source_span`). Verify: `cargo clippy -p ferret-core` is clean and a
  unit test asserts `serde_json::from_str::<SearchOutput>` accepts a golden file
  containing an integer-valued `final` field (proves `f64` not `i64`).

- [x] 2.3 Define the closed enums from `contracts/enums.md` in `enums.rs` with
  `#[serde(rename_all = "snake_case")]` and `#[non_exhaustive]` on `Stage` and
  `EngineWarningCode` only. Verify: a unit test round-trips every observed value
  in `contracts/enums.md` and rejects `"not_a_real_status"` for `SearchStatus`.

- [x] 2.4 Write the divergence markers: a `DIVERGENCES: &[Divergence]` table in
  `ferret-core` mirroring `divergences.md`, each with an `id` and a `reason`
  string. Verify: a unit test asserts every id in `divergences.md` appears in the
  table (parse the markdown, compare ids) so the two cannot drift.

## 3. Error envelope and its two projections

- [x] 3.1 Implement `ErrorCode`, `Stage`, and `ToolError` with `Display` and
  `std::error::Error`. Verify: a unit test asserts `ToolError` serializes to
  `{error, error_reason, stage, hint?}` with `hint` omitted when `None`.

- [x] 3.2 Implement the CLI projection: `CliFailure<T>` that flattens the tool
  payload and appends a prose `error` plus optional `http_status`,
  `challenge_class`, `solve_method`. Verify: a unit test deserializes
  `parity/golden/fetch/c01.json`'s result into `CliFailure<FetchOutput>` and
  re-serializes it equal to the original JSON tree.

- [x] 3.3 Implement the MCP projection: `StageEnvelope` and a test that the same
  `ToolError` rendered through it yields a machine code in `error` and the prose
  in `error_reason`. Verify: a unit test asserts the two projections of one
  `ToolError` differ in exactly the documented fields.

- [x] 3.4 Split the machine-failure codes from the page-failure codes in
  `ErrorCode`, with a helper `is_machine_failure()`. Verify: a unit test asserts
  `BrowserUnavailable` and `ModelUnavailable` are machine failures while
  `HttpStatus`, `BlockedByChallenge` and `Timeout` are not.

## 4. Shape-parity harness

- [x] 4.1 Create `xtask/parity` with a `check` binary that walks
  `parity/golden/{search,fetch}/*.json`, deserializes each `result` into the
  matching Rust type, and reports failures per file. Verify:
  `cargo run -p ferret-parity -- check` exits 0 against the current golden
  set. (Package split during apply: `parity` moved out of `xtask` so a broken
  generated file cannot block its own regeneration — see design.md.)

- [x] 4.2 Add the round-trip comparison: re-serialize the deserialized value and
  compare against the original as a normalized JSON tree (key order ignored,
  numeric equality across `u64`/`f64`). Verify: a fixture test injects a
  deliberately renamed field into a copy of a golden file and asserts the check
  fails naming that path.

- [x] 4.3 Add presence-condition assertions: for every path whose presence in
  `contracts/fields.json` is below 100%, assert the Rust output's presence equals
  the golden's presence for that file. Verify: a test constructs a `SearchOutput`
  with `cross_encoder: Some(..)` for a fast-tier golden and asserts the check
  fails with a message naming the tier and the path.

- [x] 4.4 Wire the divergence exemptions: when a check fails on a path covered by
  a `DIVERGENCES` entry, report `known divergence: <id> — <reason>` and do not
  fail. Verify: a test asserts an exempted mismatch reports the divergence id and
  exits 0, while an unexempted mismatch exits non-zero.

- [x] 4.5 Add `xtask/parity` to CI as the blocking gate, and document the
  invocation in `README.md` under "Running it". Verify: the CI config contains
  the step and a local `cargo run -p xtask --bin parity -- check` from a clean
  checkout exits 0 with no network.

## 5. Regeneration guard

- [x] 5.1 Add `parity/derive-contract.mjs --check` mode: regenerate into a temp
  directory and diff against `contracts/`, failing on any difference. Verify:
  editing `contracts/fields.md` by hand makes the mode exit non-zero with the
  edited file named; reverting it makes it exit 0.

- [x] 5.2 Document the regeneration workflow in `README.md`: change fixtures or
  the derivation script, regenerate, commit both golden and contract together.
  Verify: the README section names both commands
  (`node parity/capture.mjs`, `node parity/derive-contract.mjs`) and states that
  `contracts/` is never hand-edited.

## 6. Cache schema declaration

- [x] 6.1 Copy the reference migration SQL into
  `crates/ferret-core/migrations/` verbatim and add a digest check that fails if
  a file differs from `~/workspace/wigolo/src/cache/migrations/`. Verify:
  `cargo test -p ferret-core migrations_digest` passes, and mutating one byte in
  a copied file makes it fail.

- [x] 6.2 Assert the table and column names the specs depend on (`url_cache`,
  `search_cache`, `domain_routing`) exist in the copied schema, so a rename
  upstream breaks the test rather than the port. Verify:
  `cargo test -p ferret-core schema_contract` fails when a column in the spec is
  renamed in the copied SQL.

## 7. Close-out

- [x] 7.1 Run `openspec validate establish-contracts` and confirm zero warnings.
  Verify: command exits 0 with no `[WARNING]` lines.

- [x] 7.2 Confirm all three known divergences are still accurate by re-reading
  the cited golden files. Verify: each id in `divergences.md` still cites a file
  that exists and still shows the behavior described.

## Workflow follow-up

- Archive this change once the shape check is wired into CI, so the main
  `openspec/specs/core/*` files become the standing contract for `m0` onward.
- The `m0` change must deserialize reference output in its degradation-parity run
  to surface any field the 71-call capture never triggered (design.md, Risks).
