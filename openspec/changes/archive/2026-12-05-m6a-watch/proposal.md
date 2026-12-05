# Watching a URL, lazily

## Why

The `watch_jobs` table has existed since the schema was mirrored in `establish-contracts` and has
never held a row. It is the last of the reference's tools whose *state* this project already
owns — and it is the one place where a cache is not just a cache: a watched URL is a promise to
look again, which is the only sense in which this tool is not a one-shot request.

It also needs two things the last two changes built: the change detector from `m6-cache`
(hash plus, on that surface, status) and the token-free part of extraction. That is why it is
here and not earlier.

## What changes

- **The SSRF guard**, ported in both of the reference's policies: the strict one `watch` uses,
  and the permissive one `fetch`/`crawl` are documented to use. Two policies in one file, because
  the whole risk is that they drift.
- **The job store** — create (idempotent by fingerprint), list, get, delete, status, record a
  check, and the overdue query. The fingerprint is sha256 over
  `url \0 interval \0 selector`; both halves of that were found by running the reference against
  the same table, and both would have been silent: a space instead of a NUL, or the raw string
  instead of its hash, gives a *different* id, so a shared table holds two rows for one URL.
- **The lazy scheduler**: no daemon. A check runs when asked, or when another tool call notices
  the job is overdue; the sweep is spawned so it never inflates the caller's latency, and it
  guards its own re-entrancy because a check is itself a fetch.
- **Webhook delivery** with `redirect: none`. A public webhook can answer 307 to
  `http://127.0.0.1/admin`, and a client that follows has re-issued the POST at an address the
  guard refused.
- **The `watch` tool** — six actions, `{error, error_reason, stage, hint}` refusals, and the
  reference's caveat on every mutation: a job created by a one-shot process will not fire until
  something stays alive to sweep it.
- **`ferret watch add|list|run|pause|resume|rm`**, mirroring the reference's verbs.
- **13 captures** in a data directory of their own — watch writes jobs *and* re-fetches, so
  capturing it into the baseline would have changed the `cache stats` goldens. Shape parity goes
  from 106 to **119 files**.

## Explicitly not covered

- **The resolved-address SSRF re-check** (`guardResolvedHost`) and address pinning. It needs a
  serving surface to matter, and that is `m8-serve-ops`. Said out loud rather than implied by the
  presence of a guard: the literal-hostname guards do not stop a public name that resolves to a
  private address.
- **`selector`-scoped diffs.** The column is persisted, as in the reference, and the diff is
  full-page. The reference logs the same limitation.
- **A real diff between the two bodies.** A watch stores one hash and no old body, so a detected
  change reports a line count of the new body — the reference's own comment calls this an
  approximation. The `diff` tool is where two bodies are compared.
- **Webhook retry, backoff and a queue.** Fire and forget, as in the reference.

## Parity claimed

Shape parity over 119 captures, and **11 of 13 fixtures compared offline** by value — the four
refusals character for character, plus the fingerprint ids, idempotency, status transitions and
staleness arithmetic. The two live fixtures compare structure only: a hash of a live page is a
fact about the moment it was fetched, and the page changed between the capture and this change.
