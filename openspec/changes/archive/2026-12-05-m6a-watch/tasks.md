# Tasks

## 1. Evidence first

- [x] 1.1 Thirteen fixtures over create, idempotency, list, interval floor, SSRF, bad scheme,
      unknown job, first check, repeat check, pause, delete and no verb —
      `parity/fixtures/watches.json`
- [x] 1.2 `capture.mjs` learns the tool, **and gives it its own data directory**: watch writes jobs
      and re-fetches, so capturing it into the baseline would have moved the `cache stats` goldens
- [x] 1.3 The fixture's own mistake taught the shape: `run <url>` fails because a job id is a
      fingerprint, not a URL — so the goldens now reference jobs by the id they are given
- [x] 1.4 Contract: eighth tool, **119 captures**; one `WatchJob` for two paths
      (`DUPLICATE_STRUCT_PATHS`), `WatchJobStatus` as a closed enum with the source-derived
      `errored`, and the change report's never-captured fields as source-derived

## 2. The guard

- [x] 2.1 `guard_url` — schemes, loopback, unspecified, RFC 1918, link-local, CGN, and IPv6 in
      every spelling including the IPv4-mapped and IPv4-compatible bypass classes
      — `private_ipv6_in_every_spelling_is_refused`
- [x] 2.2 `guard_fetch_url` — loopback exempt, metadata blocked in every mode, private ranges
      behind `FERRET_FETCH_ALLOW_PRIVATE` — `the_fetch_guard_lets_local_development_through`,
      `the_fetch_guard_keeps_metadata_blocked_in_every_mode`
- [x] 2.3 One test asserts the two policies differ on exactly loopback
      — `the_two_guards_differ_on_exactly_loopback`
- [x] 2.4 Wired into `fetch` and `crawl` (permissive) and `watch` (strict); the resolved-address
      re-check is named as `m8-serve-ops` work, not implied

## 3. The jobs

- [x] 3.1 The fingerprint: sha256 over a NUL-separated triple — `the_fingerprint_is_the_reference_s_exactly`,
      asserting both captured ids as literals
- [x] 3.2 Idempotent create — `creating_the_same_job_twice_returns_the_first`,
      `a_different_interval_is_a_different_job`
- [x] 3.3 Staleness at read time, floored — `staleness_is_a_function_of_now_not_of_the_row`
- [x] 3.4 Overdue arithmetic, and a paused job never fires
      — `a_new_job_is_not_overdue_until_its_interval_has_passed`, `a_paused_job_never_fires`

## 4. The tool

- [x] 4.1 Six actions with the reference's refusals and their sentences
- [x] 4.2 The single-create pair and the batch path, validating every URL before persisting any
- [x] 4.3 A **404 is a check that ran** — the defect this change found in its own first version
- [x] 4.4 A 120 s ceiling per check, reported as an error naming the ceiling
- [x] 4.5 Webhook delivery with `redirect: none`, 3xx reported as a failed delivery
- [x] 4.6 Lazy sweep: spawned, re-entrancy-guarded, released by a `Drop` guard
- [x] 4.7 MCP tool, `WatchParams`, and the sweep called from every other tool method (7 sites)
- [x] 4.8 `ferret watch add|list|run|pause|resume|rm` with the caveat on mutations

## 5. Close-out

- [x] 5.1 `crates/ferret-fetch/tests/watch_parity.rs` — **11 of 13 fixtures compared offline**,
      count asserted; four refusals character for character
- [x] 5.2 The two live fixtures as `--ignored`: baseline then unchanged
- [x] 5.3 Cross-implementation: the reference reads a job this port wrote, and the reverse —
      which is how **both halves of the fingerprint bug** were found (a space instead of a NUL,
      and the raw string instead of its hash). Recorded as D-6 that the *file* name differs
- [x] 5.4 `cargo test --workspace` — 454 tests
- [x] 5.5 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 5.6 `cargo run -q -p ferret-parity -- check` — 119 files
- [x] 5.7 `node parity/derive-contract.mjs --check`, `openspec validate --all`

## Outcome

Eight of the reference's ten tools, 119 captures.

Two defects in this change were found by instruments rather than by reading: the fingerprint
(shared-table test against the reference) and the 404 handling (a live check against a page that
had gone away). Both would have shipped silently — the first as two rows per watched URL, the
second as "the page is gone" being reported as a failed check.

Not ported and named: the resolved-address SSRF re-check and address pinning, selector-scoped
diffs, a real two-body diff, and webhook retry.
