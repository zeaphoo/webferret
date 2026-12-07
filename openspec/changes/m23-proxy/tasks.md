# Tasks — the outbound proxy

## 1. Configuration

- [x] 1.1 `proxy_url`, `use_proxy`, `no_proxy`, validation, `effective_proxy()`/`no_proxy_hosts()`.
      — `cargo test -p ferret-config --lib`.
- [x] 1.2 Loopback always bypasses.

## 2. Clients

- [x] 2.1 `ferret-http` (HTTP rung, model clients). — `tests/fetch_proxy.rs`
- [x] 2.2 `ferret-tls` `SessionSpec.proxy` (TLS rung, engine sessions). — same suite
- [x] 2.3 Browser `--proxy-server` with credentials stripped. — `browser::tests`

## 3. Docs

- [x] 3.1 `docs/spec/proxy.md`; browser-session flags; README env example.
- [x] 3.2 Ledger entry and the four boundaries.

## Gate

`cargo test --workspace` green, snapshot regression unchanged, clippy clean.
