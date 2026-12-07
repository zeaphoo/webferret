# Proposal — m23: an outbound proxy

## Why

Every outbound request this install makes — page reads, the TLS rung, engine sessions, the browser,
model clients — left from the host's own address. An install behind a proxy had no way to say so, and
the reference has supported `WIGOLO_PROXY_URL` all along.

## What Changes

- `FERRET_PROXY_URL` (`http`/`https`, optionally with inline credentials), `FERRET_USE_PROXY` (a
  switch that keeps the URL), and `FERRET_NO_PROXY` (extra bypass hosts).
- Applied to `ferret-http` (HTTP rung, model clients), `ferret-tls` (TLS rung and engine sessions) and
  the browser launch (`--proxy-server`, credentials stripped).
- Loopback always bypasses the proxy.
- A non-`http(s)` URL is refused at startup, naming the field.

## What is NOT covered

- **SOCKS.** Different failure semantics; refused rather than half-supported.
- **Browser proxy authentication.** Chrome cannot take credentials on the command line; the browser
  rung uses the endpoint unauthenticated and a demanding proxy answers 407.
- **Credential storage.** No keychain integration; the environment is the recommended home.
- **`proxyBypassOnChallenge`.** Routing around an operator's proxy is a consent decision.
- **A per-request proxy.** It is an install property, like the reranker.

## Accountability

- **Snapshot regression**: unchanged; no wire field is added.
- **Tests**: config validation and the bypass list, a local forward proxy serving the HTTP and TLS
  rungs for an unresolvable host, a loopback origin reached with zero proxy requests, and the browser
  argument's credential stripping.
