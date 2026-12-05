# Design

## D1 — the port is a transcription, because the algorithm is the contract

Diff output is a format, not a summary: `@@ -1,3 +1,4 @@` with two context lines is what
`patch` consumes, and "roughly what changed" is not an answer anyone can apply. So the
engine is the reference's, function for function, and the six captures are the check.

The pieces that are load-bearing and easy to get subtly wrong:

| piece | why it matters |
|---|---|
| LCS as a packed table | the backtrack has to agree with the table or the edit script is not minimal |
| pairing delete+insert runs into `modified` | git's semantics; without it every edit counts as one removal plus one addition |
| two context lines, hunks split when more than four equal lines intervene | this is the difference between a diff `patch` accepts and one it does not |
| trailing context trimmed to two | otherwise a diff ends with context the header did not count |
| word granularity re-tokenises, keeping whitespace runs | dropping whitespace tokens glues words together in the emitted hunk text |

## D2 — `changed: false` carries no diff, and that is the contract

An identical pair answers `{changed: false, summary: all zeros}` and **nothing else** — no
`unified_diff`, no `hunks`. The capture proves it (d02). Emitting an empty diff string would
be a different value for the same meaning, and a caller branching on the field's presence
would take the wrong branch.

## D3 — `granularity` does not change the unified diff

The capture for the word-level request (d05) shows `unified_diff` still line-shaped, with
the whole line removed and re-added. Granularity selects how *hunks* are computed, not how
the unified diff is rendered — and the summary's `total_changed_chars` is 86 for that case,
i.e. counted over the token-level edit script while the rendered diff is line-level.

That combination looks like an inconsistency and is the reference's behaviour. It is kept,
and the test asserts it, because "the port made their output consistent" is a difference.

## D4 — `total_changed_chars` counts both sides of every change

`changedCharsFromOps` sums the length of every deleted line and every inserted line. For
d06 (`keep\nremove me\nkeep too` → `keep\nkeep too`) that is 9 = the length of "remove me".
For d01 it is 25 = "line two" (8) + "line TWO" (8) + "line four" (9). A modified line
therefore costs both its old and new text — which is what makes the number comparable across
granularities, and is why the doc comment in the reference says so twice.

## D5 — the sides are texts, and a URL is a shortcut to one

`old` and `new` each take either `markdown` or `url`; a URL is resolved from the cache, and a
miss is `cache_miss` with the instruction to fetch first. That is the reference's behaviour
and it is also the only one that can be tested deterministically: the diff itself never
fetches.

## D6 — what is named rather than approximated

`granularity: section` and the caps are not implemented. Both are recognised values, so a
caller asking for a section diff gets a notice naming the granularities that work rather
than a line diff wearing the wrong label — the same rule `extract` set for its unimplemented
modes.

## Measured

`the_captured_diffs_reproduce` compares the **entire payload** for all six fixtures, offline,
as a normal test rather than an `#[ignore]`d one: the inputs are strings in the repository.

## Risks

| risk | mitigation |
|---|---|
| a quadratic LCS over a large page | deferred with the caps, and named: this port has no size guard yet |
| a subtle hunk-header difference that only shows on a large diff | six fixtures is a thin corpus; the fixtures chosen exercise modified, added, identical, from-empty, word and summary |
| `granularity: section` silently falling back | it returns a notice instead |
