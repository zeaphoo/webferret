# The cache filter

`cache` does four things — read, clear, change-check, stats — and the first three take the same
three narrows, alone or together:

| narrow | matches |
|---|---|
| full-text query | pages whose indexed text matches, AND-ed |
| URL pattern | a SQL `GLOB` over the **normalised** URL |
| `since` | `fetched_at` later than a date |

They intersect: every narrow that is present must hold. A `search` and a `clear` given the same
filter must select the same rows — a clear that removed a different set than the search reported is
data loss with a plausible receipt — so the narrows are read into one list and rendered twice, once
as a joined `SELECT` and once as a `DELETE ... WHERE id IN (subquery)`, because a `DELETE` cannot
join.

## The URL pattern

The pattern sees the **normalised** URL. `https://www.example.com/a` is stored as
`https://example.com/a`, so a pattern written with `www.` matches nothing. A capture found this; it
is the trap in this feature.

## The full-text query

Full-text terms are **AND-ed**, unlike `find-similar`, which OR-s them: `postgres replication`
finds pages mentioning both, not pages mentioning either.

### Making user text safe

`MATCH` reads `-`, `*`, `:`, `(`, `)` and `"` as syntax, so unquoted user text is not a search — it
is either a syntax error or something else entirely. The rules:

1. A plain word — letters, digits, underscore, optionally a trailing `*` for a prefix search —
   passes through unchanged.
2. A reserved word (`AND`, `OR`, `NOT`, `(`, `)`) passes through, so a caller who wrote `foo OR bar`
   still means it.
3. An already-quoted run of text passes through, so a caller who wrote a phrase gets a phrase.
4. Anything else is wrapped in double quotes with inner quotes doubled.
5. **An odd number of quotes is stripped before anything else.** One stray quote otherwise makes the
   rest of the query a broken phrase, which matches nothing: the caller sees "no results" when the
   truth is that their query was mangled. Dropping the quotes leaves the words they typed.

A query that is whitespace only yields an empty expression, and the caller treats that as no query
at all rather than as no restriction.

## Ordering

- With a full-text query: best match first (`rank`), which is what a search means.
- Without one: newest first, because a caller who filtered by URL pattern asked "what do I have",
  not "what ranks".
- An empty filter selects nothing to clear and clears nothing; "delete everything" is a different
  request with its own name.

## Change detection

A re-fetch is compared against the previous read, and **status counts as much as the body**: a 200
that became a 404 with an identical body is a change. A page never fetched before has not changed
*from* anything, so the verdict is "unchanged" with no summary.

The previous values are read **before** the fetch, because this build's fetch path writes what it
read: comparing against the store afterwards would compare the page with itself. That is why the
comparison takes its previous values as arguments and the reading is separate.

Hash, status and body come from **one** read: three values read together, and an edit between two
reads would compare a hash against a body it never had.

A change reports the previous hash, a diff summary, and — when only the status moved — the previous
status, so a caller can tell a 200→404 from an edit.

## Stats

Rows, characters and a time span. The size counts the markdown and the stored HTML in **characters**
(`LENGTH`), not the database file, converted to mebibytes and rounded to six decimals.

`oldest` and `newest` are empty strings on an empty store: the contract reports `''` rather than
null, and a caller reading `oldest` should not have to special-case nothing.

## Acceptance

| pin | means |
|---|---|
| `postgres replication` finds the page with both, not the page with one | AND, not OR |
| `postgres "replication` finds the same page | the stray-quote strip |
| a balanced phrase stays a phrase | already-quoted input |
| `foo OR bar`, `replic*`, `rust -async`, `a(b)` | operators kept, wildcards kept, others quoted |
| a `www.`-prefixed pattern matches nothing, the normalised one matches | the URL is normalised |
| two narrows intersect | they are AND-ed |
| a clear removes exactly what the search reported | one narrow list, two renderings |
| an empty filter clears nothing | "delete everything" has its own name |
| a 200→404 with the same body is a change | status counts |
| an identical read is unchanged with no summary | the early return |
| an unknown URL is unchanged | nothing to differ from |
| six-decimal rounding, and `''` on an empty store | stats |
