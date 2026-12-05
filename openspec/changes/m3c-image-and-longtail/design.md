# Design

## D1 — two result shapes, one array each

`search`'s `images[]` is an array of objects (`url`, `alt`, `source_url`, `thumbnail_url`,
`width`, `height`, `title`) and `fetch`'s is an array of strings. The generator's
`handwritten.rs` has recorded that trap since the contract was captured; until now the
search one was never populated, so nothing could get it wrong.

The rule this change implements is the reference's: a result carrying an `image_url` *is*
an image result, and `images[]` is built from those. It is filled when

- the call is `category: images` — always, because image data is then the primary payload
  and not an opt-in extra, or
- the caller asks for images explicitly.

`width` and `height` travel together or not at all: a single dimension cannot drive layout,
and half a pair is more confusing than none. The adapter enforces that at parse time rather
than the aggregation, so a hand-built result cannot break it.

## D2 — images go over the plain client, and that is a measurement

`ddg-image` is the one engine in the pool that must **not** use the browser-shaped session.
The reference measured it: the token bootstrap page and `i.js` answered 4 of 4 queries on a
plain request, while every browser identity tried on an engine session got a 202 challenge
from `i.js`.

That is the opposite of the general engines, where a plain client is what gets refused — a
reminder that "what a real browser does" is not a property of the client but of the pair
(client, origin). The adapter therefore asks for the plain client explicitly and says why in
a comment, because the next person to "make it consistent" would break it.

`i.js` also needs a `Referer` header; without it the endpoint answers an HTML error page
that fails to parse as JSON, which reads as "no results" rather than "refused".

## D3 — a key-gated engine is absent, not failing

The reference's pools decide at construction: `brave` is pushed only when a key is
configured, `github-code` only when a token is. A pool with a key-gated entry in it would
otherwise spend one request per query learning that the key is missing, and report an engine
failure for a configuration choice.

So a pool entry can now be declared `keyed: Key::Brave | Key::GitHub`, and `pool_for` appends
it only when that key is set. The consequence is the one that matters for comparison: with no
keys configured — which is the default, and what a fresh install has — the code pool is five
engines and the general pool has no Brave, exactly as the reference's pools are built.

`FERRET_BRAVE_API_KEY` and `FERRET_GITHUB_TOKEN` follow the existing config rules: env beats
file beats default, and an unknown key is a startup error.

## D4 — the long-tail three are reachable, and still not run by default

`mojeek`, `marginalia` and `mwmbl` are the engines the reference measured and then marked
`optIn`: mojeek answers most keyless callers with a challenge page, marginalia rate-limits a
shared public key aggressively, mwmbl was on topic for 16 of 20 probes.

They stay `optIn` here, which means two things: a default query is unchanged, and
`--engines mojeek` now actually dispatches it instead of silently dispatching nothing. The
second is the bug being fixed; the first is why it is not a behaviour change.

## D5 — the roster is complete, and the table can say so

After this change the port has all 22 of the reference's engines, with two declared
exceptions that are not engines the reference has either on a default install:
`RssFeedEngine` (needs configured feeds) and the key-gated pair when no key is present.

That completeness is worth stating precisely, because an engine count is the kind of number
that quietly becomes a lie: the count is 22 *code paths*, of which a default install
dispatches the same subset the reference does.

## Risks

| risk | mitigation |
|---|---|
| `ddg-image`'s vqd bootstrap is scrape-shaped and can break | a missing token is a hard error naming the bootstrap, not an empty result; the parser is tested against both token shapes |
| image results pollute text results | `images[]` is built from `image_url`, and the images vertical's pool contains only image engines |
| a key-gated entry silently disappears when the key is unset | a test asserts the default pools match the reference's token-free pools, and `DECLARED_NOT_BUILT` now only lists what genuinely does not exist |
| the long-tail engines are unreliable and slow | they are `optIn`, so a caller has named them; the ledger's rest still applies |
