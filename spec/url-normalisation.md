# Cache keys: what counts as "the same page"

The unique index is on the **normalised** URL. Two implementations that disagree about what "the same
page" means end up with two rows for one page, and neither can read the other's cache — so this is one
of the few places where reproducing a quirk is the cheaper choice than improving on it.

## The transformations, in order

1. Parse. **An unparseable URL is kept exactly as written** rather than rejected: a store that refuses
   to cache an odd URL is worse than one that caches it under its own spelling.
2. Lowercase the scheme and host, and strip **one** leading `www.` from the host.
3. Drop query parameters that identify a campaign rather than a page: `utm_source`, `utm_medium`,
   `utm_campaign`, `utm_content`, `utm_term`, `utm_id`, `fbclid`, `gclid`, `msclkid`, `mc_cid`,
   `mc_eid` — and anything else beginning `utm_`, so the explicit `utm_*` entries in the list are
   redundant by construction.
4. Sort the remaining parameters by name, then by value.
5. Drop a trailing slash — with the quirk the reference has, see below.

The **fragment is not normalised away**: `…/a#top` and `…/a#install` are two keys for one document,
because the reference keeps it. Recorded because a reader would expect the opposite.

The **scheme is part of the identity**: `http://` and `https://` are different pages, because they can
be served differently and one may redirect to the other.

## The trailing-slash quirk

The reference's rule looks only at the **end of the serialised URL**, not at the path. Two consequences,
both faithful and both surprising:

- `https://example.com/a/` normalises to `https://example.com/a` — the slash goes.
- `https://example.com/Path/?a=1` keeps its slash, because the URL ends with `1`. So `/Path/?a=1` and
  `/Path?a=1` are **two rows** for one page.

A bare origin loses its slash too: `https://example.com/` and `https://example.com` are one page.

This is kept rather than fixed because the unique index is shared with captures taken against the other
implementation; "fixing" it would make the two disagree about the same page. It is recorded as a known
consequence rather than left to be rediscovered.

## Acceptance

| pin | means |
|---|---|
| `HTTPS://Example.COM/Path` → `https://example.com/Path` | scheme and host fold; the path's case is kept |
| `https://www.example.com/a` → `https://example.com/a` | one leading `www.` |
| `https://www.example.com/www.x` → `https://example.com/www.x` | only a leading one |
| `…?utm_source=news&utm_medium=email&a=1` → `…?a=1`; `…?fbclid=xyz` → `…` | campaign parameters |
| `…?b=2&a=1` → `…?a=1&b=2` | sorted |
| `…/a/` → `…/a`, but `…/` → `…` | the trailing slash |
| `/Path/?a=1` keeps its slash and differs from `/Path?a=1` | the quirk, asserted |
| `http://example.com/a` ≠ `https://example.com/a` | the scheme is identity |
| `not a url` is returned unchanged | the abstention |
| `…/a#top` and `…/a#install` are two keys | the fragment is kept |
| a differently-cased scheme, host, `www.` and a campaign parameter together normalise to one key | the whole rule at once |
