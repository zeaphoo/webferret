# Tasks — stealth hardening

## 1. Fingerprint

- [x] 1.1 `ferret-fetch::stealth`: platform tokens, UA sanitising, launch args, init script,
      renderer check.
      — `cargo test -p ferret-fetch --lib stealth`.
- [x] 1.2 Session: `launch_stealth`, `--disable-gpu` removed, per-page overrides before `goto`,
      post-render WebGL warning.

## 2. Policy

- [x] 2.1 Config: `stealth` mode, `stealth_timezone`, validation.
- [x] 2.2 `harden()` matrix: off / auto-on-challenge / on / explicit `mode=stealth`.
      — `lib::tests::hardening_follows_the_configured_mode`.
- [x] 2.3 `mode=stealth` starts static and bypasses the cache read.
      — `lib::tests::a_stealth_request_starts_cheap_and_skips_the_cache`.

## 3. Surfaces + docs

- [x] 3.1 MCP/CLI accept `mode=stealth`; refusal removed.
- [x] 3.2 `docs/spec/stealth.md`; fetch-view, browser-actions, protocol, README.
- [x] 3.3 Ignored browser test for the observable fingerprint.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean.
