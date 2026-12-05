# Design

## D1 — an id that two implementations can share

`watch_jobs.id` is `sha256(url \0 interval \0 selector)`.

Two details are load-bearing and both are invisible in a terminal. The separator is a **NUL
byte**: the reference's source reads
`` `${url} ${intervalSeconds} ${selector ?? ''}` `` because a NUL renders as nothing, and a
space-separated hash produces a different id. And the triple is **hashed**: the first version of
this port returned the raw string, which produced a longer, readable id that the reference could
not read back.

Both were found the same way — by pointing the reference at a table this port had written. The
failure mode in each case is silent: two rows for one watched URL, each implementation dutifully
checking its own.

## D2 — lazy execution is a contract, not an implementation detail

There is no daemon, so a job only fires when something else is happening. The reference says so
in a `notice` on every mutating reply, and this port says so too, with its own binary's name in
the sentence. A caller who creates a job from a one-shot CLI process and expects it to run has
been told otherwise in the response they already have.

The sweep is `tokio::spawn`ed rather than awaited: a check fetches a page, and a `search` call
must not inherit that latency. It is also re-entrancy-guarded with an atomic flag released by a
`Drop` guard, because a check is itself a fetch and the sweep must not recurse — and because a
flag that a panic can leave set would disable the scheduler for the life of the process.

## D3 — a 404 is a check that ran, not a failed check

The first version of `run_check` treated anything but a clean fetch as an error. That is wrong
for this tool in a way that only shows up on the page that matters: a watched page that goes away
answers 404, and "the page is gone" is the single most important thing a watch can report.

So the test is "did an exchange happen" — `http_status.is_some()` — not "was it 2xx". A body that
came back gets hashed, whatever status carried it. This is also what the reference does, which is
why its captured baseline for a page that now 404s still has a hash.

The asymmetry with `cache --check-changes` is deliberate: that report has a field for a status
flip and compares it; a job has one hash column and compares bodies. Both are the reference's.

## D4 — the webhook client is built here, not borrowed

`ferret-http` has a client with the project's policies. The webhook does not use it, because the
one thing that matters is `redirect: none`: a public webhook that answers 307 to a loopback
address would otherwise have the POST re-issued there, past a guard that had already said no.
That is a property of the delivery, not of fetching, so it is ten lines with a client whose
policy is stated at the call site.

## D5 — two guards, one file

`guard_url` (strict) and `guard_fetch_url` (permissive, loopback exempt) sit next to each other
with a test that asserts they differ on exactly loopback — because the failure mode of having two
policies is that they stop differing where they should, or start differing where they should not.
`fetch` and `crawl` are wired to the permissive one; `watch` to the strict one, since a job
persists and re-fetches on a schedule.

## D6 — a hash of a live page is not a fixture

The live comparison cannot assert the captured hash: `https://example.com/watch-check` answered
with a body when the capture ran and answers 404 now. Comparing hashes across time compares two
moments, not two implementations. So the live test asserts the *shape* — a first check reports
`changed: false` and a hash, a second reports no change — and the hash equality it does check is
against its own first run.

## Risks

| risk | mitigation |
|---|---|
| a watch sweeps while the process is doing something else, surprising the caller | spawned, re-entrancy-guarded, and only *overdue* jobs; the caveat is on every mutation |
| `check` has no reference-side bound and can hang the tool call | a 120 s ceiling, reported as an error with the reason |
| a shared `watch_jobs` table drifts on the fingerprint | the two reference ids are asserted as literals in a unit test |
| the guards are bypassed by a hostname that resolves privately | named as not covered, and `m8-serve-ops` owns it |
| the SSRF guard breaks a user's local dev workflow through `fetch` | `guard_fetch_url` exempts loopback, and a test pins that against the strict guard |
