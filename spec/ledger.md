# The engine health ledger

A rest learned in one process must hold in the next, or every process pays for the same failure again.
So each engine's health is a small JSON file under `<data_dir>/engine-health/`.

A file, not a database: the ledger needs to survive a process boundary and nothing more, and pulling
the cache's schema into a module that caches nothing would be a dependency bought for one table.

## The record

```
{ engine, lastSuccessAt?, lastFailureAt?, reason?, consecutiveFailures, restingUntil }
```

Times are epoch milliseconds. `restingUntil: 0` means "not resting". Absent optional keys are
omitted, not null.

## The backoff

```
rest(n) = min(base * 2^(n-1), 24 h)      n = consecutive failures, 1-based
```

The shift is capped at 20 so the multiplication cannot be asked for a value no number holds, and the
whole thing is capped at a day: a failure streak is a reason to stop asking for a while, not a reason
to give up on an engine forever.

A remote `Retry-After` **replaces** the computed rest, capped at the same day: the remote knows when it
will answer again better than a local curve does. A challenge is a failure like any other — a captcha
that appears once tends to appear again within minutes.

## Reading and writing

- A **missing** file is a fresh record: no known failures, not resting. That is the normal first run.
- An **unreadable or unparsable** file is also a fresh record, logged at debug. An engine whose history
  cannot be read is an engine with no known failures, which is the safe direction: it gets tried, and
  a real failure re-records itself. The alternative — treating it as resting — would let one corrupt
  file silence an engine indefinitely.
- A write is **write-then-rename**, so a concurrent reader sees either the old record or the new one
  and never a truncated one. The file name is the engine's name with everything outside
  `[A-Za-z0-9_-]` replaced, because a plugin engine's name is not a closed set.

## Rest status

`rest_status(engine)` answers "may this be dispatched now, and if not, for how long":

- nothing is returned while the engine is not resting;
- otherwise the reason and the remaining milliseconds.

A record whose `reason` is missing or unrecognised reports the generic failure reason: the engine is
still resting, and inventing `challenge` for it would be a claim about a cause nobody recorded.

The reason strings are the ones the wire uses (`challenge`, `rate-limit`, `timeout`, `error`), and the
parser for them lives **next to the enum that produces them** rather than as a reverse table in this
module. A hand-written reverse mapping beside a hand-written forward one is two tables that will
disagree.

## Snapshot

Every readable record on disk, keyed by engine, for diagnostics and for the snapshot tests. Files whose
name does not end in `.json` are skipped, which is what keeps a half-written temporary file out of the
snapshot.

## Acceptance

| pin | means |
|---|---|
| a fresh ledger reports no rest | the missing-file case |
| the first failure rests for the base interval, the second for twice that, and so on | the curve |
| a long streak stops growing at a day | the cap |
| a `Retry-After` overrides the curve, capped at a day | the remote's knowledge |
| a success clears the streak and the rest | the reset |
| a corrupt record reads as fresh and is logged, not fatal | the safe direction |
| an unrecognised `reason` reports the generic failure | no invented cause |
| a write is atomic | rename |
| an engine name that is not filename-safe is sanitised | plugin ids |
| `snapshot` skips non-`.json` files | the temporary file |
