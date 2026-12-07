# Outbound proxy

One proxy configuration for everything this install sends off the machine: the HTTP ladder, the TLS
rung, the browser launch, search-engine sessions, and the optional embedding/reranking clients.

| variable | meaning |
|---|---|
| `FERRET_PROXY_URL` | `http://host:port` or `https://host:port`, optionally `user:pass@` |
| `FERRET_USE_PROXY` | `0`/`false` keeps the URL but goes direct (default on) |
| `FERRET_NO_PROXY` | comma-separated hosts that bypass it |

Only `http` and `https` proxy URLs are accepted. A `socks5://` URL is refused at startup with a
message naming the field, rather than silently ignored — a proxy setting that does nothing is worse
than one that fails.

## What goes through it

- **The HTTP rung** (`reqwest`): both schemes, with inline credentials.
- **The TLS rung** (`wreq`): same, so the impersonated handshake leaves through the proxy too.
- **Engine sessions** (`wreq`, built by `Session::from_config`): the search lane uses the same egress.
- **The browser launch**: `--proxy-server=<scheme>://host:port` on the managed Chrome.
- **Embedding and reranking clients**: they build the same `HttpClient`, so a remote model service
  follows the same egress policy.

## Loopback always bypasses

`localhost`, `127.0.0.1` and `::1` are in the bypass list whether or not the caller added them. A
local test server, a sidecar, or a model service on the same machine must not be sent to a remote
proxy: it would fail, and the failure would look like the local service is down.

`FERRET_NO_PROXY` adds hosts (suffixes included); it never removes the loopback entries. Entries are
matched by the underlying clients' `NoProxy` rules (host or suffix).

## Credentials

An inline `user:pass@` is supported by the HTTP and TLS clients and passed to them as credentials, not
as part of the URL string. Two consequences:

- The config file is not world-readable: if you persist `FERRET_PROXY_URL` in
  `$FERRET_DATA_DIR/config.toml` with credentials, restrict that file (`chmod 600`). Environment
  variables are the recommended home for a credential.
- **The browser rung cannot authenticate.** Chrome has no command-line proxy-credential option; the
  launch receives the endpoint with the userinfo stripped (a password on a child's argv would also
  leak it to every process on the machine). The daemon logs a warning, and a proxy that *requires*
  auth answers `407` — reported as a page failure. There is no `keychain`/credential-store integration
  in this build.

## Boundaries

- **No SOCKS.** The clients can be built with it, but a SOCKS proxy has different failure semantics
  (DNS resolution location, no HTTP status); it is not configured here, and the URL is refused rather
  than half-supported.
- **No per-request proxy.** The proxy is an install property, like the reranker: two answers produced
  through different egresses are not comparable, and a caller toggling it per request would not be
  able to tell which one they read.
- **No proxy for `ferret open`/`ferret pack`.** They serve local files; nothing leaves the machine.
- **No `proxyBypassOnChallenge`.** The reference can retry one fetch directly when a datacenter proxy
  is the likely blocker. That is a consent decision — someone who set a proxy set it for a reason —
  and it is not implemented.

## Acceptance

| pin | means |
|---|---|
| a bad URL (`socks5://`, no scheme) is refused naming `proxy_url` | `config::tests::a_bad_proxy_url_is_rejected` |
| `use_proxy=0` keeps the URL but goes direct | `config::tests::the_proxy_is_off_until_a_url_is_configured_and_can_be_bypassed` |
| loopback is always in the bypass list | same test |
| an unresolvable host is served through the HTTP rung's proxy | `tests/fetch_proxy.rs` |
| the TLS rung leaves through the proxy and still reports `tls-impersonation` | same suite |
| a loopback origin is reached directly, with zero proxy requests | same suite |
| the browser launch strips credentials and keeps the endpoint | `browser::tests::the_browser_proxy_strips_credentials_and_keeps_the_endpoint` |
| a configured proxy reaches the manager, and `use_proxy=0` removes it | `browser::tests::a_configured_proxy_reaches_the_browser_manager` |
