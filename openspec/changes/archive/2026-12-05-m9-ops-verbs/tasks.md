# Tasks

## 1. Evidence first

- [x] 1.1 Fixtures for `status`, `health` (with no daemon), `doctor`, `verify` — `parity/fixtures/ops.json`
- [x] 1.2 `capture.mjs` learns `--tool ops`: a literal argv, because an ops verb takes flags and a
      subject-less command rather than a tool payload
- [x] 1.3 Four captures. `verify` exits 1 on the reference **because it has no LLM key**, which is
      exactly the capability this build does not have either — its `synthesis: fail` becomes
      `synthesis: skipped` here, and the difference is recorded
- [x] 1.4 Ten serve-surface captures (`parity/golden/serve/`) taken for `m9a-rest-serve`: `/health`,
      `/v1/tools`, `/openapi.json`, a `/v1/diff` round trip, the CLI-shape refusal, an unknown path, a
      wrong method, an invalid body, a missing bearer token, and the bare root. Not consumed by this
      change, and deliberately kept: capture-before-build, and the reference is version pinned

## 2. Status

- [x] 2.1 The status bag with the reference's fields and its mixed casing
      — `the_status_bag_has_the_reference_s_fields_and_its_honest_states`
- [x] 2.2 Absent subsystems report `missing`, not the reference's `ok` (D1)
      — `a_fresh_install_reports_what_it_does_not_have`
- [x] 2.3 `status` does not create a database as a side effect of asking how big it is
      — `asking_does_not_create_a_database`
- [x] 2.4 The client probe: JSON under a key path, TOML for Codex, Claude Code deferred to its own state
      — `a_json_entry_under_the_right_key_path_counts_as_wired`,
      `a_toml_entry_is_read_without_a_second_parser_dialect`,
      `an_unparseable_file_is_unwired_rather_than_an_error`

## 3. Health

- [x] 3.1 The report: `status`/`searxng`/`browsers`/`cache`/`uptime_seconds`
- [x] 3.2 `not_installed` is distinguished from `not_initialized` and is still `healthy`: a browser that
      is not there installs on first use
      — `a_missing_browser_is_healthy_and_named`
- [x] 3.3 A daemon that is not running is a `down` value with exit 1, not an error
      — `a_daemon_that_is_not_there_is_a_down_report_not_an_error`
- [x] 3.4 A daemon answering with an unknown state is a parse failure, so a typo cannot become `ok`
- [x] 3.5 The probe never downloads a browser to find out whether one exists

## 4. Doctor

- [x] 4.1 Seven checks: `data-dir`, `cache`, `browser`, `engines`, `searxng`, `reranker`,
      `embeddings` — plus `breakers`, which is `skipped` because its ledger is per-process
      — `a_working_install_is_ok_and_still_names_what_it_lacks`
- [x] 4.2 The `fixable` → `fixes` invariant, asserted in both directions
      — `a_missing_browser_is_a_fix_not_a_failure`
- [x] 4.3 A failure with no command is `fixable: false` and gets no invented fix
      — `an_unwritable_data_directory_is_a_failure_without_a_fix`
- [x] 4.4 Added checks are recorded as decisions (`ADDED_CHECKS` in the parity test), so a new one
      cannot appear silently

## 5. Verify

- [x] 5.1 Five capabilities, the reference's names and order
      — `the_verify_report_has_the_reference_s_five_capabilities_in_its_order`
- [x] 5.2 `skipped` never counts as a hard failure, so a browserless machine verifies
      — `a_skipped_capability_is_not_a_hard_failure`
- [x] 5.3 `synthesis` says `skipped` and why, rather than `fail`
- [x] 5.4 The wiring probe rolls up to one line, in the reference's wording
      — `wiring_rolls_up_to_one_line`, `no_clients_at_all_is_skipped_rather_than_failed`

## 6. The SSRF gap

- [x] 6.1 `guard_serve_target`: a loopback literal is refused when the daemon is remote-exposed, and
      allowed when it is not — `the_serve_guard_refuses_loopback_literals_only_when_remote_exposed`
- [x] 6.2 `guard_resolved_target`: every resolved address back through the literal guard, through an
      injectable `Resolver` so the test pins addresses rather than DNS
      — `a_public_host_resolving_to_metadata_is_refused`,
      `one_bad_address_among_good_ones_is_enough_to_refuse`,
      `loopback_resolution_is_allowed_locally_and_refused_when_remote_exposed`
- [x] 6.3 **`fetch` had no guard at all** (D7): the literal half now runs, after the cache lookup and
      before the ladder — `a_metadata_alias_is_refused_before_the_network`,
      `a_link_local_address_is_refused_even_with_the_private_lan_opt_in`,
      `loopback_still_works_because_local_development_is_the_promise`,
      `a_scheme_that_is_not_http_is_refused`
- [x] 6.4 Redirect hops and rebinding named as uncovered, in the function that would have to change (D6)
- [x] 6.5 `FERRET_FETCH_RESOLVED_GUARD` documented as diagnosis-only, because `0` reopens the bypass

## 7. Wiring

- [x] 7.1 `ferret-config`: `daemon_host` (127.0.0.1), `daemon_port` (3333), `fetch_resolved_guard` (on),
      and one `parse_flag` for every boolean (D8) — `the_daemon_listens_on_loopback_and_3333_by_default`
- [x] 7.2 `ferret status|health|doctor|verify [--json]`; machine output on stdout, prose on stderr,
      meaningful exit codes (D9)

## 8. Two wire defects the parity test caught

- [x] 8.1 `doctor` emitted `installChannel` where the reference emits `install_channel` — my first
      version tidied the mix of conventions and broke the names (D5)
- [x] 8.2 `status`'s agent rows emitted `display_name` where the reference emits `displayName` — same
      cause, found by comparing key sets rather than the fields I expected

## 9. Close-out

- [x] 9.1 `ops_parity.rs` — 5 status + 2 health + 5 doctor + 5 verify comparisons, all offline except
      the two probes that must be, plus the list of documented differences asserted as exactly the
      differences the tests skip
- [x] 9.2 Live: `ferret status --json` (2 pages, 19 answers, 9 migrations), `ferret doctor --json`,
      `ferret health --json` → `{"status":"down","error":"connection refused"}` exit 1,
      `ferret verify --json` → search/fetch/extract pass, synthesis skipped, wiring fail
- [x] 9.3 `cargo test --workspace` — 586 tests
- [x] 9.4 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets` — 0
- [x] 9.5 `cargo run -q -p ferret-parity -- check` — 133 files
- [x] 9.6 `openspec validate --all`

## Outcome

Four ops verbs, and the SSRF guard this build had been missing on the one tool that fetches by name.

The pattern in the two wire defects is worth recording: both were me **tidying an inconsistency the
reference ships**. One program, two casings, in the same object. The parity test compares key *sets*,
so it caught both on the first run — which is the argument for comparing shapes rather than asserting
the fields you remembered.

The third finding was not a defect but an absence: `fetch` had no SSRF guard. `watch` got one in
`m6a-watch` because a persisted job is a standing promise, and nobody noticed that the tool whose whole
job is "fetch this URL" had none. The resolved-address guard was written first and is what exposed it —
a literal guard that only fires when the target answers is not a guard.
