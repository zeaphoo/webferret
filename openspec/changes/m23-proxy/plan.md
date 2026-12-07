# Implementation plan — the outbound proxy

1. **Config first**: one place decides whether a proxy exists and which hosts bypass it, so the
   clients cannot disagree.
2. **Clients**: apply at construction (HTTP, TLS, browser), not per request.
3. **Browser**: strip credentials into a `--proxy-server` value; warn once, because Chrome cannot
   authenticate.
4. **Tests**: a local forward proxy plus an unresolvable target proves traffic actually went through
   it; a loopback origin proves the bypass.

## Risks

- **A proxy silently not applied.** The integration test uses a `.invalid` host, so a direct fetch
  cannot pass.
- **Local services routed out.** Loopback is added to the bypass list unconditionally.
- **Secrets in argv.** The browser argument never carries credentials.
