# Tasks

Every task names the command or test that proves it done. Offline-checkable work
comes first.

## 1. Find the cause

- [x] 1.1 Build a probe that measures on-topic results through the real adapter and
      parser, not by counting substrings in the HTML
      — `cargo run -q -p ferret-search --example bing_probe`
- [x] 1.2 Control for everything but the code path: run the probe and the CLI on the
      same query, interleaved, same minute
      — probe 3/3 clean, CLI 0/3; recorded in `design.md`
- [x] 1.3 Test and reject the six earlier hypotheses, recording how each was tested
      — `design.md` §"Where the investigation went"
- [x] 1.4 Identify the query-string difference against the reference source
      — `bing.ts` `params = { q, setlang: 'en', form: 'QBRE' }`
- [x] 1.5 Identify the pool-budget interaction: preparation was inside the query clock
      — `design.md` D2
- [x] 1.6 Re-measure the profile/platform matrix now that the query string is right
      — `bing_probe chrome142|chrome149 × macos|windows fresh`, table in `design.md` D4

## 2. Fix the query shape

- [x] 2.1 Extract `search_url(query, country)` and use the reference's parameters
      — `the_query_carries_the_measured_on_topic_shape` in `bing.rs`
- [x] 2.2 Add `cc` only for a non-US country
      — `a_us_country_is_the_default_shape_and_is_not_sent`
- [x] 2.3 Drop the hand-written `Accept` header that contradicted the profile's own
      — code comment in `bing.rs`; measured as not the cause, kept out on principle
- [x] 2.4 Confirm the port answers on-topic for the fixtures that were failing
      — `ferret search "zig comptime" --json` → 10 results, `Comptime | zig.guide` first

## 3. Move preparation out of the query budget

- [x] 3.1 Add `EngineClient::prepare` and `Engine::prepare` with a no-op default
      — `cargo build --workspace`
- [x] 3.2 Call it for every selected engine, concurrently, before the clock in
      `SearchService::search`
      — `orchestrator.rs`, `join_all`
- [x] 3.3 Implement it in the three adapters by delegating to the client
      — `cargo build --workspace`
- [x] 3.4 Confirm the first search of a process is no longer abandoned
      — `ferret search "rust async runtime tokio" --json` → 10 results, `partial`;
      was `failed`/0 results before

## 4. Handle a decoy answer

- [x] 4.1 Add `is_decoy(query, results)` with the measurement in its documentation
      — `a_set_of_unrelated_pages_is_a_decoy`, `a_single_on_topic_result_is_enough…`,
      `an_empty_set_is_not_a_decoy` in `engines/mod.rs`
- [x] 4.2 Retry at most once, in the Bing adapter, and report the better attempt
      — `cargo test -p ferret-search`
- [x] 4.3 Keep the warm-up body drain, with its comment corrected to say it is
      correctness and not the fix
      — `ferret-tls/src/lib.rs` `visit()`

## 5. Measure and record

- [x] 5.1 Full degradation-parity run, `--repeat 3`, report kept with the change
      — `live-parity-run.md`; 7 agreed, 12 disagreed, port 3/3 stable on 17 of 19
- [x] 5.2 Classify every disagreement by cause, and name the ones that belong to the
      next change
      — `design.md` D5: 10 are the reference receiving decoys, 2 are array-query
      fan-out (`t01`, `m01`)
- [x] 5.3 Say plainly that the 15/19 target of the previous change was the wrong
      target, with the evidence
      — `design.md` D5
- [x] 5.4 Keep `bing_probe` as a maintained diagnostic, trimmed of the flags that
      tested disproved hypotheses
      — `crates/ferret-search/examples/bing_probe.rs`
- [x] 5.5 Update `README.md`: the engine-lane section, the profile default's
      justification, and the parity numbers
      — `README.md`

## 6. Close-out

- [x] 6.1 `cargo test --workspace`
- [x] 6.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 6.3 `cargo run -q -p ferret-parity -- check` — shape parity must not regress
- [x] 6.4 `node parity/derive-contract.mjs --check`
- [x] 6.5 `openspec validate m1a-engine-query-shape`

## Outcome

The port and the reference now disagree on 12 of 19 fixtures, and in 10 of those the
port is the one returning on-topic results. That is not a parity win — it is a parity
number measured against a reference that is currently being served decoys, and
`design.md` D5 records it as such rather than claiming the target.

What did get fixed is everything that was the port's own fault: the query shape, the
budget, and the missing decoy retry. Before this change the port was answering
`off_query` with zero results on 8 of 19 fixtures while the reference answered; now it
answers on nearly all of them and the disagreement has inverted.
