# Tasks — TLS rung and domain routing

## 1. The rung

- [x] 1.1 `ferret-fetch` depends on `ferret-tls`; one client per install, built from
      `FERRET_FETCH_TLS*`.
- [x] 1.2 `tls_attempt` sharing the HTTP response handling (refactored to `finish_response`).
- [x] 1.3 Starting rung and connection-failure retry in the ladder.
      — `cargo test -p ferret-fetch --lib` and `--test fetch_tls`.

## 2. Routing

- [x] 2.1 `ferret-store::routing`: read with TTL, record ok/blocked, mark browser, promote TLS.
      — `cargo test -p ferret-store --lib routing`.
- [x] 2.2 `starting_tier_with` and `note_routing` in the fetch ladder.
      — `lib::tests::a_learned_preference_changes_the_starting_rung`,
        `lib::tests::routing_observations_are_recorded_from_evidence`.
- [x] 2.3 Config: `learn_routing`, `tls_success_threshold`.

## 3. Docs

- [x] 3.1 `docs/spec/tls-tier.md`, `docs/spec/domain-routing.md`, protocol/README.
- [x] 3.2 Ledger entry and known-imperfect notes.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean.
