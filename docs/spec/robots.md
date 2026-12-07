# `robots.txt`

A crawler that ignores `robots.txt` is not an incomplete crawler, it is a rude one, so this is not
deferrable the way sitemaps are.

## What is honoured

| directive | meaning |
|---|---|
| `User-agent: *` | the only agent group that applies |
| `Disallow: <path>` | a prefix that may not be fetched |
| `Allow: <path>` | a prefix that may |
| `Crawl-delay: <n>` | seconds between requests to this host |

**Only the wildcard group is honoured.** A site that lists `Disallow: /` under a named agent and
nothing under `*` is crawled. That is the reference's behaviour and it is kept, because "improving" it
would make the two implementations disagree about which pages exist.

Group membership follows the file's own grouping: a `User-agent` line starts a group, and directives
after it belong to it until the next `User-agent`. Consecutive `User-agent` lines share one group, so
`User-agent: Googlebot` followed by `User-agent: *` makes the following directives ours.

## Matching

The **longest** matching prefix wins, and on a tie `Allow` wins. A rule with no directive value is
ignored rather than stored, so `Disallow:` (empty) means everything is allowed — which is what the
empty value means.

A path matches by prefix: `Disallow: /private` covers `/private` and `/privateer`. That is the
directive's meaning, not an oversight.

## What is not implemented

- **Wildcards and anchors.** `*` and `$` in a rule path are compared as literal characters, so
  `Disallow: /*.pdf$` matches nothing and such a page would be crawled. This is the reference's
  behaviour, kept for the same reason as the wildcard-group rule: two implementations that disagree
  about which pages exist produce two different crawls. The limitation is stated rather than silent.
- **`Sitemap:`** — collected for the crawl strategies that seed from sitemaps, and never treated as
  a permission. See [`sitemaps.md`](sitemaps.md).
- **Agent matching.** There is no `webferret` group lookup; only `*` applies.

## Parsing

A line is split at its first `:`; the directive is matched case-insensitively and trimmed, the value
is trimmed with its case kept (paths are case-sensitive). Anything unrecognised is ignored rather than
fatal: a malformed `robots.txt` must not stop a crawl, and a nonsense document yields "everything is
allowed", not an error.

## Acceptance

| pin | means |
|---|---|
| `Disallow: /private` refuses `/private/page` and allows `/public/page` | the prefix rule |
| `Disallow: /docs` + `Allow: /docs/public` allows `/docs/public/x` and refuses `/docs/private` | the longest rule wins |
| `Disallow: /a` + `Allow: /a` allows | the tie |
| a named-agent-only file allows everything | the wildcard-group rule |
| `Disallow:` with no value allows everything and stores no rule | the empty value |
| `Crawl-delay: 2.5` is read as 2.5 seconds | the delay |
| a nonsense document allows everything and reports no delay | the abstention |
