# Who may call the daemon, and on what host

Two gates, and the pair exists because they cover different mistakes.

## The bind gate

Runs **before the socket opens**. Three ways to pass:

| bind host | token | `--allow-unauthenticated` |
|---|---|---|
| loopback | — | — |
| anything | set | — |
| anything | — | set |

Anything else is refused at startup, with a message naming both ways out. A refusal rather than a
warning, because nobody reads startup warnings — and finding out your tool is open to the network by
reading a security advisory is the failure this prevents.

**Loopback** means the loopback spellings and nothing else: `localhost`, `127.0.0.0/8`, `::1`. There
is no name resolution: an unknown host is treated as remote, which is the direction it is safe to be
wrong in. `0.0.0.0`, `::` and any LAN address are remote.

## The request gate

Runs before every request.

**With a token configured**, a bearer token is required and compared in constant time. The scheme name
is matched case-insensitively, because HTTP auth schemes are case-insensitive: `bearer x` and
`Bearer x` are the same credential, and refusing one is a client bug nobody can debug. An authenticated
request skips the Host allowlist — it is not the DNS-rebinding case, because rebinding cannot guess a
token.

**Without a token** (loopback bind, or the explicit override), the request must satisfy both:

- the `Host` header must be `localhost`, `127.0.0.1`, `[::1]`, or the configured bind host;
- there must be **no `Origin` header at all**.

Both exist for the same reason. A loopback bind is protected by nothing but loopback, and DNS
rebinding is what turns that into a remote attack: an attacker's page resolves their own hostname to
`127.0.0.1`, and the browser then sends requests with `Host: attacker.example` to a server that never
asked to serve it. Refusing a foreign Host closes that; refusing any Origin closes the plain
cross-site case. This API has no CORS story because it has no browser story.

One asymmetry is deliberate: a **remote-exposed bind with the override** skips the Host allowlist —
the operator said so — but never the Origin check, which costs nothing to keep and still separates a
browser from a CLI.

## The token

Resolution order: the environment variable, then the file it names. A token is trimmed, and an empty
or whitespace-only value means **no token** — one predicate for "is a token set", shared by both gates,
because two predicates would eventually disagree and the disagreement would be a daemon that refuses
to bind and then accepts everything.

A token file that cannot be read is **no token**, not an error: fail closed, and let the bind gate say
that no token is configured.

## The comparison

Constant time, so a wrong token takes as long as a wrong token with a correct first byte. A `==` on two
strings returns at the first differing byte, which leaks the prefix length; over a local network that
is not a practical attack, and a comparison that is obviously correct costs four lines.

Lengths are compared first and unequally-long inputs return immediately, which does leak the token's
length. That is a deliberate stop: the leak is not usable against a token that is not being guessed in
under a second, and hashing both sides to hide it would be a hash of a secret for no gain.

## Acceptance

| pin | means |
|---|---|
| a token configured refuses a missing, wrong or differently-cased token | the compare |
| a token configured allows a foreign Host **with** the token | rebinding cannot guess a token |
| open mode allows `127.0.0.1`, `localhost`, `[::1]` and refuses a foreign Host | the allowlist |
| open mode refuses any `Origin` | the cross-site case |
| no Host header at all is refused | absence cannot be loopback |
| a remote bind with the override still refuses an `Origin` | the one asymmetry |
| `bearer` in any case is accepted | the scheme is case-insensitive |
| the bind gate refuses `0.0.0.0` with no token and names both overrides | the startup refusal |
| loopback spellings are accepted and `0.0.0.0`, `::`, `127.0.0` are not | the bind predicate |
| an empty token is no token; the env wins over the file; an unreadable file is no token | the resolution order |
