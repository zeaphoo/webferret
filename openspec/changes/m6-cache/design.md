# Design

## D1 — the sanitizer is one function, and it means two different things

`find-similar` sends an OR of key terms; the `cache` sends whatever the caller typed, which FTS5
reads as AND. Both go through `sanitize_fts_query`, exactly as the reference funnels both through
`sanitizeFtsQuery` — an OR-joined string passes through untouched because `OR` is a reserved word
and the quoted terms stay quoted.

That means `python cache postgres replication` finds pages mentioning both terms, while
`find-similar "logical replication"` finds pages mentioning either. Two tools, one function,
opposite conjunction. It is worth stating because it looks like a bug from either side.

## D2 — a query of pure operators is an error, not an empty answer

`sanitize_fts_query("AND OR")` keeps the reserved words reserved, so FTS5 rejects it. The
reference does the same and returns `{error: 'fts5: syntax error near "AND"'}`. The port returns
the same sentence, taken from the database rather than re-worded: the alternative — swallowing it
into `results: []` — would report "the cache has nothing" about a query that never ran.

## D3 — the token budget uses a real tokenizer, and is one token off

A "four characters per token" estimate is wrong by a third on markdown, where links and code
fences tokenize denser than prose. `--max-tokens-out 8000` would quietly deliver 5,000.

So the cl100k vocabulary is compiled in (`magi-tokenizer`), and counts are real. It is not
bit-identical to the reference's `gpt-tokenizer`: on the reference's own truncated output the two
disagree by one token in 42. The first body of the `max_tokens_out` capture reproduces byte for
byte; the second lands one token earlier (` ``` ` instead of ` ```rust `). Recorded, not tuned.

## D4 — the change summary counts globally, and that is a different number

`diff-submary.ts` computes `modified = min(removed, added)` over the whole document. A rendered
diff pairs deletions with insertions run by run, which is a smaller number whenever the two are
in different places. The change detector asks the global question, so `change_summary` is its own
function with its own tests — sharing the diff engine's count would have made one of the two
wrong on an input that occurs all the time (move a line).

## D5 — the check must read the old body *before* the re-fetch

In the reference, `detectChange` reads the stored row after the router has fetched, because the
router never writes. This port's fetch path *is* the writer: re-fetching replaces the row, so a
comparison afterwards would compare the page with itself and answer "unchanged" every time.

So the previous hash, status and body are read first, and the comparison takes them as
arguments (`compare_change`). `detect_change` remains for callers where no write intervenes.

This is the kind of defect that has no symptom until it has the worst symptom: a change detector
that always says "unchanged" looks exactly like a web where nothing changed.

## D6 — the CLI does what the tool does (divergence D-5)

The reference's CLI calls `handleCache(input)` without the router, so `--check-changes` returns
`no router available for re-fetch` for every entry — captured, byte for byte. Its MCP path
passes a router and works.

The port passes its fetcher on both surfaces. A CLI that cannot do the thing its tool is named
for is a wiring omission, not a behaviour; reproducing it would make this port's CLI strictly
worse. Recorded as **D-5** with what a byte-comparing caller will see.

## D7 — the store's own numbers are the wire's numbers

`total_size_mb` counts markdown plus raw HTML in **characters**, as `LENGTH(...)` does, not the
database file on disk — the inspector's `bytes` is a different question and now lives in
`ferret cache info`. An empty store reports `oldest`/`newest` as `""` rather than null, which is
the reference's shape and what the generated type requires.

## Risks

| risk | mitigation |
|---|---|
| `check_changes` re-fetches 100 pages by default | the reference's default, and every entry fails independently; `--limit` is one flag |
| a real tokenizer grows the binary | ~1 MB of vocabulary, no model weights, no network |
| the AND-vs-OR distinction surprises a caller | it is the reference's, and both directions are tested by name |
| comparing across implementations reports everything as changed | stated in D-5; change detection is measured within one implementation |
