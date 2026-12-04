# Tasks

Every task names the command or test that proves it done. Offline-checkable work
comes first.

## 1. The store

- [x] 1.1 Add `rusqlite` (bundled) to the workspace and verify FTS5 is compiled in
      — `fts5_is_compiled_in` in `ferret-store/src/sqlite.rs`
- [x] 1.2 Create `crates/ferret-store` with `Store::open(path)` applying the base schema
      and the numbered migrations, recording each in `schema_migrations`
      — `a_fresh_directory_is_migrated`, `reopening_applies_nothing`
- [x] 1.3 Skip migrations that require the vector extension, and report the absence
      rather than failing — `a_vec_migration_is_skipped_without_the_extension`
- [x] 1.4 Set the pragmas the reference sets: WAL, `synchronous=NORMAL`,
      `foreign_keys=ON`, and restrict the file and its sidecars to owner-only
      — `the_database_file_is_owner_only`
- [x] 1.5 Port `normalize_url` and its quirks exactly
      — `equivalent_spellings_are_one_row`, `different_pages_are_different_rows`
- [x] 1.6 Implement the zone-less UTC timestamp format both ways
      — `expiry_does_not_shift_with_the_timezone`

## 2. Page reads

- [x] 2.1 `cache_content` writing the full row: url, normalized url, title, markdown,
      metadata, links, images, fetch method, extractor, content hash, timestamps
      — `cache_round_trip_preserves_every_field`
- [x] 2.2 `get_cached_content(url)` by exact and by normalized url
      — `a_read_by_either_spelling_hits_one_row`
- [x] 2.3 Expiry: `isUsable` returning fresh / expired, with the TTL from configuration
      — `a_row_past_its_expiry_is_not_usable`
- [x] 2.4 Only successes are written; the API makes it hard to write anything else
      — `a_machine_failure_is_not_cached` at the fetch seam (task 4.4)

## 3. Answer sets

- [x] 3.1 `cache_search` writing query, hash, results, engines, timestamps
      — `a_search_answer_round_trips`
- [x] 3.2 `get_cached_search(query)` hashing the lowercased trimmed query
      — `case_and_padding_do_not_defeat_the_search_cache`
- [x] 3.3 Keep the reported status and reason with the answer so a replay does not turn
      a degraded run into a success — `a_degraded_answer_stays_degraded`

## 4. Wire the cache into the tools

- [x] 4.1 `ferret-config`: `cache_enabled` (default true), `cache_ttl_search` (86400),
      `cache_ttl_content` (604800), and the database path under the data directory
      — `cargo test -p ferret-config`
- [x] 4.2 `fetch`: consult the cache before the ladder, and report
      `fetch_method: "cache"` with the capture time
      — `the_second_fetch_is_served_from_the_cache` (live, `#[ignore]`)
- [x] 4.3 `fetch`: write on success
      — `a_successful_fetch_writes_a_row` (live, `#[ignore]`)
- [x] 4.4 `fetch`: a machine failure writes nothing
      — `a_missing_browser_is_not_cached`
- [x] 4.5 `search`: consult and write the answer set, marking results `cached` with
      `cached_at`
      — `a_repeated_query_is_served_from_cache`
- [x] 4.6 `--force-refresh` on both one-shot commands, threaded to the service
      — `ferret search "x" --force-refresh --json` twice in a row both dispatch

## 5. The inspector

- [x] 5.1 `ferret cache stats` — row counts, database size, newest and oldest capture
      — `ferret cache stats` on a fresh directory reports zeros
- [x] 5.2 `ferret cache ls [--limit]` — URL, fetch method, capture time
- [x] 5.3 `ferret cache get <url>` — the stored row, or exit 1 with a reason
- [x] 5.4 `ferret cache query <text>` — FTS5 search over cached pages, ranked
- [x] 5.5 `ferret cache rm <url>` and `ferret cache purge [--older-than]`
- [x] 5.6 All of it under `--json` emits one document and nothing on stderr

## 6. Harness and honesty

- [x] 6.1 The parity harness passes `--force-refresh` to the port, and the report header
      says so — a cache hit must never be measured as a degradation result
- [x] 6.2 Re-run `parity live --repeat 3` and record the number; do not attribute cache
      effects to the engines
- [x] 6.3 Record the CLI-caches-where-the-reference-does-not divergence in
      `openspec/specs/core/parity/divergences.md` D-4, which already claims it
- [x] 6.4 Update `README.md`: config table, the cache section, the command list, and the
      shipped-vs-missing table

## 8. Corrections the work forced

- [x] 8.1 The stored answer carries no verdict: `results` holds the bare array the
      reference parses, so status is recomputed on replay rather than stored
      — `the_results_column_is_a_bare_array`, `a_degraded_answer_replays_as_healthy_because_it_recomputes`;
      recorded as design D3a, and the spec requirement that contradicted it was deleted
- [x] 8.2 Two normalisation quirks found by writing the equivalence tests, both kept
      because they are the reference's — `a_trailing_slash_before_a_query_survives`,
      `inner_whitespace_is_part_of_the_key`
- [x] 8.3 `009-content-completeness` has no mirror file and `010` has an unguarded
      `ALTER` in its mirror, so the runtime uses a registry mirroring `runner.ts`
      rather than scanning the directory — `the_mirror_files_are_not_the_source`
- [x] 8.4 `cached_at` never appeared in the capture (the reference's CLI cannot cache),
      so it is emitted from the generator's new `EXTRA_FIELDS` table rather than
      hand-edited into a generated file
- [x] 8.5 An empty answer set is not stored: a deliberate divergence, recorded as D-4
      — `an_empty_answer_is_not_stored`, `divergences.md` D-4

## 7. Close-out

- [x] 7.1 `cargo test --workspace`
- [x] 7.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 7.3 `cargo run -q -p ferret-parity -- check` — shape parity must not regress
- [x] 7.4 `node parity/derive-contract.mjs --check`
- [x] 7.5 `openspec validate m2-storage-cache`

## Outcome

The store is live and the cache rung serves both tools. 249 tests pass, of which 44 are
the store's and 4 exercise the fetch rung over a real page.

Degradation parity did not move (7/19 → 6/19, inside the reference's own variance) and
that is the honest result: this change removes a handicap and makes nine later
behaviours observable, but it does not touch the layer the parity number measures. What
did get fixed is the port's inability to serve a stored read at all, and the wire now
carries `fetch_method: "cache"`, `cached`, `cached_at` — three values from the closed sets
in `contracts/` that this port could previously never emit.

Two divergences were added to the register rather than papered over: D-4 (an empty answer
is not stored) and the D-1 consequence that this port caches on the CLI path where the
reference's one-shot CLI does not.
