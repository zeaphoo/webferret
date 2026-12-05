# The engine lane was asking the wrong question

## Why

`m1-engine-sessions` built a browser-shaped transport, measured that it changed
nothing, and closed on a negative result. It was right to be sceptical and wrong
about the cause. This change finishes the job.

The parity shape that started it:

```
reference: partial / some_engines_failed / 7–10 results
port:      failed  / off_query            / 0 results
```

Same host, same egress, same queries, same minute. From a datacenter IP against
Bing. The port was querying Bing with a URL the reference does not use, and its own
pool budget was cancelling the work before it could finish. Neither was a TLS
problem, a platform problem, or a cookie problem, which is what the previous change
spent its time on.

## What was actually wrong

Three independent defects, each found by measurement:

1. **The query string was missing the measured on-topic shape.** The reference asks
   `?q=…&setlang=en&form=QBRE`; this port asked `?q=…`. Without `setlang=en` the
   origin localises the answer from its own cookies and the caller's IP. From this
   host every query came back as pages about TikTok, Kee Wah Bakery, or property
   listings in Larvotto — under a page whose own title read `postgres logical
   replication - Search`. Measured 3 runs of 6 queries: 10 of 60 results on-topic
   without the parameters, 60 of 60 with them.

2. **The warm-up was charged to the query's budget.** Two origin visits plus the
   search regularly exceeded the pool's 3.5 s soft deadline, so the first search of
   a process was abandoned while still in flight and reported as zero results with
   `some_engines_failed`. Preparation is not query work; it now runs before the
   clock starts.

3. **There was no defence against a decoy SERP.** Bing sometimes answers with a page
   that parses cleanly, is titled with the query, and holds ten results about
   something else. One retry on the same session fixes it, and the engine is the only
   layer that can tell, because it is the layer that parses.

## What this change does NOT claim

- It does **not** reach the 15/19 degradation-parity agreement that
  `m1-engine-sessions` set as its goal. Current state is 7/19, and §Design explains
  why that number cannot be improved by work on this side: the remaining
  disagreements are the *reference* being served decoys. Closing them would mean
  reproducing its failure.
- It does **not** touch the fetch ladder, the verticals, or caching.
- It does **not** port the reference's set-level off-query guard, which is a separate
  243-line algorithm and a separate change. The one place it is needed here — telling
  a decoy SERP apart from a real one — is answered with the cheaper per-result test
  that already exists.

## Relationship to `m1-engine-sessions`

That change built a correct thing and measured it badly, and its own design notes say
so. This change keeps its structure — pinned profile, per-engine jar, warm-up,
degraded transport in telemetry — and corrects five specific things it got wrong or
never finished. Its archived `design.md` is left as it was written, because a change
should not have its record of a negative result rewritten after the fact; the
correction lives here, with the evidence.

## Parity layer this change is accountable for

**Degradation parity.** Shape parity must not regress: the check over all 71 captures
stays green, and the wire shapes do not change at all. Ranking parity remains
unmeasurable from this host.
