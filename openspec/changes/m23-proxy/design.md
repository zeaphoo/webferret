# Design — the outbound proxy

## One setting, every client

The proxy is applied where clients are built, not at each call site: `HttpClient::new`,
`Session::new`, `BrowserManager::new`. That is the same shape as the reranker and the embedding
client — an install property, read once — and it is why a new call site cannot forget it.

## Loopback is not optional

`localhost`, `127.0.0.1`, `::1` are added to the bypass list in `Config::no_proxy_hosts`, so a caller
cannot accidentally send a local sidecar or test server to a remote proxy. The failure mode otherwise
is confusing: the local service looks down, and the proxy logs a request for a host it cannot reach.

## Credentials: passed where possible, stripped where not

`reqwest`/`wreq` accept credentials as structured fields. Chrome does not: its `--proxy-server` flag
has no auth form, and embedding `user:pass@` in it is ignored (when not an error). Passing a password
on a child's argv would also expose it through `ps`. So the browser receives the endpoint only, and
the daemon warns once — a 407 is then reported as a page failure rather than an unexplained
challenge.

## Why the URL is validated instead of normalised

A `socks5://` proxy or a bare `host:port` is refused at startup with the field named. Silently
dropping an unparseable proxy would make every request leave from an address the operator did not
choose, which is exactly the failure a proxy is meant to prevent.

## Divergence

The reference splits inline credentials into the OS keychain, and can bypass the proxy once on a
challenge. This build keeps credentials in the environment (documented), and does not bypass: an
operator who set a proxy set it for a reason.
