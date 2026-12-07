# Spec Delta — fetch/proxy

## Purpose

One outbound proxy for page traffic, engine sessions, the browser and the model clients.

## ADDED Requirements

### Requirement: One install-level proxy

`FERRET_PROXY_URL` SHALL accept an `http` or `https` proxy URL, optionally with inline credentials;
`FERRET_USE_PROXY=0` SHALL keep the URL but connect directly. Any other scheme SHALL be refused at
startup, naming `proxy_url`.

#### Scenario: a SOCKS URL
- **WHEN** `FERRET_PROXY_URL=socks5://127.0.0.1:1080`
- **THEN** startup fails naming `proxy_url`

### Requirement: Every outbound client follows it

The HTTP rung, the TLS rung, engine sessions, the browser launch and the embedding/reranking clients
SHALL use the configured proxy when it is active.

#### Scenario: an unresolvable host
- **WHEN** the proxy is configured and a page on a `.invalid` host is fetched
- **THEN** the page is served through the proxy

### Requirement: Loopback bypasses

`localhost`, `127.0.0.1` and `::1` SHALL always bypass the proxy, in addition to `FERRET_NO_PROXY`.

#### Scenario: a local origin
- **WHEN** a proxy is configured and a `127.0.0.1` page is fetched
- **THEN** the origin is reached directly
- **AND** the proxy receives no request

### Requirement: The browser launch carries no credentials

The browser SHALL receive `--proxy-server=<scheme>://host:port` with any userinfo removed.

#### Scenario: a proxy with credentials
- **WHEN** `FERRET_PROXY_URL=http://user:pass@127.0.0.1:3128` is set
- **THEN** the browser launch carries `http://127.0.0.1:3128`
- **AND** a warning says the browser cannot authenticate
