# Watch

A job is a URL, an interval, and a promise to look again. There is no scheduler process: a check runs
when a caller asks for it, or when another tool call notices the job is overdue.

Thirteen captures pin this tool (`testdata/snapshots/watch/`). Eleven are offline — create, list, pause,
delete and four refusals — and two reached the network.

## 1. The job

| field | rule |
|---|---|
| `id` | 64 hex characters: `sha256(url \0 interval_seconds \0 selector)`. NUL-separated, so a URL ending in a digit and an interval cannot collide with a different pair. The selector is the empty string when there is none. |
| `url` | as given, after validation (§3) |
| `interval_seconds` | integer, at least 60 |
| `status` | `active`, `paused`, or `errored`. A stored status outside that set reads back as `errored` — an uninterpretable row must stop being scheduled, not start. |
| `notification` | `inline` by default, or a webhook URL |
| `created_at` | epoch milliseconds |
| `last_check_at` | epoch milliseconds, absent before the first check |
| `last_content_hash` | hex sha256 of the extracted text, absent before the first successful check |
| `staleness_seconds` | **computed at read time**, not stored: `now_seconds - (last_check_at or created_at) / 1000`, floored. Negative before the first interval elapses, which is why the captures show `-120`. |

`id` is a hash and not a counter for a reason that cost a bug to learn: a job's identity has to be
derivable from what a caller supplies, so that `watch add` twice is one job rather than two rows. It
also means two different implementations agree on the id for the same inputs, which is what makes the
captured ids checkable as literals.

## 2. Actions

Six verbs, and an unknown or missing one is a refusal, not a default:

```
watch add <url> [--interval=SECONDS] [--selector=CSS] [--notify=URL]
watch list
watch run <job_id>
watch pause <job_id>
watch resume <job_id>
watch rm <job_id>
```

* **add** — creates, or returns the existing job when the computed id is already present. Both
  responses carry `job` (the single job) and `jobs` (the full list, which is the same shape a caller
  lists with). An idempotent add is a success, not a conflict: a caller that retries should not have
  to distinguish.
* **list** — `jobs` only.
* **run** — one check, now (§4). An unknown id is `watch job not found: <id>`.
* **pause** / **resume** — flip `status` between `paused` and `active`; both return the job list and
  the notice.
* **rm** — delete, and return the job that was removed. A caller needs to see what it deleted; an
  empty list would be indistinguishable from "there was nothing there".
* Every mutating action carries `notice`, which says jobs only run while something is serving. A
  mutation without it looks like a silent no-op write.

Every response carries `jobs`, including the refusals — as an empty array. That is not decoration: a
caller reads `error` to know it failed and `jobs` to know what exists, and a missing key would make
two different failures look the same.

## 3. Validation, and what is refused

Refusals are sentences, character for character from the captures, because a caller greps them:

| input | refusal |
|---|---|
| `--interval 5` | `interval_seconds must be >= 60` |
| `http://127.0.0.1:8080/admin` | `url resolves to a loopback / private IPv4 (127.0.0.1)` |
| `file:///etc/passwd` | `url uses a forbidden protocol (file:)` |
| `run no-such-job` | `watch job not found: no-such-job` |
| no verb | the usage line (§2's four-line form, single line) |

The loopback refusal is the **strict** SSRF policy, and it is stricter than the one `fetch` uses on
purpose: `fetch` exempts loopback because a local dev server is the documented use case, while a
**watch job persists**. A loopback target that a caller could only reach with one deliberate request
becomes a URL the tool re-fetches on a schedule, forever, without anyone asking again. Cloud-metadata
addresses are refused in every mode, in both policies.

Unknown `--interval` values are a refusal rather than a clamp: a caller who asked for a 5-second
interval should learn that the floor is 60, not silently receive one check per minute.

## 4. A check

One check, in order:

1. Read the job. Refuse if it does not exist.
2. Fetch the URL through the ordinary fetch path — the same ladder, the same cache, the same
   extraction.
3. Extract the watched region: the whole extracted text, or only the text a `--selector` matches.
   Every match contributes, in document order, with internal whitespace collapsed per match. A
   selector that is unparseable, that matches nothing, or a read that produced no markup, is a
   **failed check** with an `error` — not an empty view. An empty view would hash the same forever
   after a site renamed a container, which is the failure a scoped watch exists to prevent.
4. Hash it: sha256 hex over that text.
5. Compare with `last_content_hash`:
   * **no previous hash** — the first check establishes a *baseline*. `changed` is `false`, and the
     hash is stored. This is the capture `w09`: the first run of a fresh job reports no change. It
     could be argued that "we had nothing and now we have something" is a change; it is not what a
     watch is for, and reporting it would make every new job fire a false alarm.
   * **hash equal** — `changed: false`.
   * **hash differs** — `changed: true`, plus a diff summary of the old and new text (§5).
6. Store `last_check_at` and, when the fetch succeeded, `last_content_hash` and the text.
7. Deliver: `inline` means the report comes back in this response; a webhook URL means an HTTP POST
   with the same payload.

**A failed check still updates `last_check_at`.** A page that answers 500 or times out is not a reason
to retry it on every subsequent call for the rest of the process's life; the interval governs, and an
interval measured from the last success would hammer exactly the target that is struggling.

**A page that went away is a result, not an error.** An HTTP status that came back — including 404 —
is a check that ran. The distinction that matters is "we reached the server and it said no" versus
"we could not reach the server", and only the second is a failed check. (A watched page that
disappears is the single most important thing a watch can tell you; conflating it with a transport
error loses it.)

## 5. The report

```
{ "url": …, "changed": bool, "current_hash": …,
  "previous_hash": …,          // absent when there was no previous hash
  "diff_summary": …,           // present only when changed
  "fetched_at": … }            // epoch ms
```

`diff_summary` is the one-line form specified in `diff.md` §… (the change-summary function), not a
rendered diff: a webhook receiver wants "3 lines added, 1 line removed, 0 lines modified", not a
patch.

## 6. Delivery

* **inline** — the reports ride in `changes_since_last`.
* **webhook** — one HTTP POST per report, `content-type: application/json`, **redirects refused**.
  A public webhook that answers `307` to `127.0.0.1` would otherwise re-issue the POST past a guard
  that had already said no.
* A webhook URL passes the same strict guard as the watched URL, at creation time.
* A delivery failure is logged and does not fail the check: the content was still compared, and the
  hash still moved.

## 7. Overdue jobs

A job is overdue when `staleness_seconds >= interval_seconds` and its status is `active`. There is no
daemon, so the sweep runs when a caller asks for it — on a `watch` action, or opportunistically when
another tool is called. Two rules:

* the sweep is **spawned, not awaited**: a job that takes twenty seconds must not inflate an
  unrelated `search` by twenty seconds;
* it is **re-entrancy guarded**, because a check is itself a fetch and a leaked guard would disable
  the scheduler for the life of the process.

## 8. Not specified here

* **Retention.** Jobs are kept until deleted; nothing expires them.
* **Selector semantics beyond hashing.** A selector scopes the hashed and diffed text; it does not
  change how the page is fetched, and it cannot see inside a shadow root.
* **Concurrency between two processes.** The store is SQLite with a busy timeout, so two processes
  interleave rather than corrupt, but nothing coordinates which one runs an overdue check.
* **Selector semantics beyond extraction.** The selector is passed to the extractor; how it matches
  is `extract.md`'s problem.

## 9. How to check an implementation

Eleven captures run offline: create, idempotent create, list, four refusals, pause, delete, and the
no-verb usage line. What can be compared to the byte:

* the four refusal sentences, exactly;
* the job id for a given `(url, interval, selector)` — the captures carry real ones;
* `job` and `jobs[0]` being the same object;
* the second `add` returning the **first** job's `created_at`, which is what idempotency means;
* status transitions and the per-action `notice`.

What cannot, and must not be faked: `created_at` and `staleness_seconds` are clock readings. A
comparison that asserted them would fail for the right reason at the wrong time.
