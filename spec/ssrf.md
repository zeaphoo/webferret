# Server-side request forgery guards

A fetch takes a URL from a caller and asks a server to open a socket to it. That is the whole
feature and the whole risk: the caller chooses the target, and a target can be the machine's own
services, its private network, or a cloud instance-metadata endpoint. Three guards, one policy.

## What counts as a forbidden target

Every check reduces to classifying an **address**, and the classification is one function used by all
three guards. The ranges:

| class | addresses | code |
|---|---|---|
| loopback | `127/8`, `::1` | private target |
| unspecified | `0.0.0.0`, `::` | private target |
| this network | the rest of `0/8` | private target |
| private LAN | `10/8`, `172.16/12`, `192.168/16` | private target |
| carrier-grade NAT | `100.64/10` | private target |
| link-local | `169.254/16`, `fe80::/10` | **metadata** |
| unique-local | `fc00::/7` | private target |
| public | everything else | — |

Two names are also recognised, because a name costs nothing to reject and the address behind it may
change: `localhost` / `localhost.localdomain` are loopback, and `metadata.google.internal` is
metadata.

IPv4 addresses embedded in IPv6 are **unwrapped and re-classified**, in every spelling (`::ffff:a.b.c.d`
and the deprecated IPv4-compatible `::a.b.c.d`). The URL parser already normalises the numeric tricks
— `0177.0.0.1` (octal), `0x7f.0.0.1`, `2130706433` and `127.1` all arrive as `127.0.0.1` — so the
guard sees a real address rather than the text that was typed.

Only `http:` and `https:` are accepted. Every other scheme is refused by code, before any address
question is asked.

## The three guards

They differ in exactly one dimension: **what the caller's choice of target means**.

| guard | loopback | private LAN / CGN | link-local | who uses it |
|---|---|---|---|---|
| strict | refused | refused | refused | `watch` |
| fetch | **allowed** | opted in by flag | refused | `fetch`, `crawl` |
| serve | as fetch, then refused if remote-exposed | as fetch | refused | `serve` |

Why the differences:

- **`watch` is strict because a job persists.** A loopback target that a caller could only reach with
  one deliberate request becomes a URL re-fetched on a schedule, forever, without anyone asking
  again.
- **`fetch` allows loopback because a local dev server is a documented use.** The promise is worth
  keeping; the private LAN needs an explicit opt-in (`FERRET_FETCH_ALLOW_PRIVATE=1`) because a home
  network device is a real use and a private server farm is a real attack, and only the caller knows
  which this is.
- **Link-local is refused in every mode.** `169.254/16` is where instance metadata lives; it is not a
  target anyone fetches on purpose.
- **`serve` on a non-loopback bind refuses loopback even though `fetch` allows it.** A remote caller
  who can make the daemon fetch `http://127.0.0.1:8080/` can probe the box's own services. On a
  loopback bind there is no such caller, so the fetch policy applies unchanged.

Unspecified, this-network and unique-local addresses are refused in every mode: `0.0.0.0` is not a
device, it is "all interfaces".

## The resolved-address check

The guards above see the **literal** host, so a public name whose record points at a blocked address
passes them. The second gate resolves the name first and runs **every** address through the same
classification:

- any blocked address among the answers refuses the whole URL — a host with one good and one bad
  record is a host that may reach the bad one;
- a name that does not resolve is **not** a bypass: there is nothing to connect to;
- loopback resolution is allowed or refused by the same policy as a loopback literal;
- on success the validated addresses are returned, so a caller can pin the socket to one of them and
  close the window between the check and the connection.

The resolver is injected, so the guard's decisions are testable without owning a DNS record.

## What is not covered

- **Pinning.** This build checks before the socket and does not yet pin the connection to the checked
  address, so it closes the static-record case and not the rebinding case. That is written here
  because the presence of a guard reads like more coverage than there is.
- **Redirect hops.** A redirect to a blocked address is a new URL; whether it is re-checked is the
  fetcher's business, and this module does not claim it.
- **DNS rebinding** between the check and the connection. Out of scope in the reference too.

## Acceptance

| pin | means |
|---|---|
| a public URL, an IPv4 literal and a public IPv6 are allowed | the allow path |
| `file:`, `ftp:`, `gopher:` and `data:` are `bad_protocol`; empty and unparsable are `invalid_url` | the scheme gate runs first |
| `127.0.0.1`, `127.1.2.3`, `0.0.0.0`, `10.1.2.3`, `192.168.1.1`, `172.16.0.1` are refused by the strict guard | loopback and private LAN |
| `169.254.169.254` and `metadata.google.internal` are **metadata** | the code a caller keys on |
| `[::1]`, `[::]`, `[fe80::1]`, `[fd00::1]`, `[::ffff:127.0.0.1]` are refused | IPv6 in every spelling |
| the fetch guard allows `localhost`, `127.0.0.1` and `[::1]` | the local dev promise |
| metadata is refused with the private-LAN opt-in **on** | link-local is never a target |
| `192.168.1.10` needs the opt-in, and `0.0.0.0` is refused even with it | the flag's scope |
| the strict and fetch guards differ on loopback and not on private LAN | the dimension they differ in |
| a public name resolving to `169.254.169.254` is refused as metadata | the resolved gate |
| one bad address among good ones refuses the URL | every answer is checked |
| a name that does not resolve is `Unresolved`, not a refusal | nothing to connect to |
| a loopback resolution is allowed locally and refused when remote-exposed, and the override opens it | the serve policy |
| a remote-exposed bind refuses a loopback literal; a local bind does not; a public target is unaffected | the serve gate adds one rule |
| an IPv6 loopback resolution is recognised when remote-exposed | the resolution check is not IPv4-only |
