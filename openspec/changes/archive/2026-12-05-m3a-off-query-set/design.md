# Design

## D1 — a correction to the record first

`m3-intent-verticals` closed with a note that three of its remaining disagreements were
"labelling, and they are ours": that the pool reason said `some_engines_failed` where the
reference said `off_query` for the same empty outcome. That reading was wrong, and the
per-engine telemetry shows why:

```
tokio spawn blocking
  reference: bing error, soft-deadline timeout            → some_engines_failed
  port:      bing ok, 0 results                           → some_engines_failed
```

The labels agreed. What differed was whether the engine had anything, and the reason the
reference alternated between `off_query` and `some_engines_failed` across runs was that
its own Bing request sometimes timed out — the flapping, not the labelling.

The real defect is the one found by looking at a case where both sides had results:

```
error[E0499] cannot borrow as mutable
  reference: 10 results from bing, 2 kept
  port:      10 results from bing, 0 kept
```

The correction is recorded here rather than edited into the archived change, for the same
reason `m1a` records its own: a change's record of what it believed should not be
rewritten after the fact.

## D2 — ported, not invented

`is_off_query_set` is the reference's function, clause for clause. The parts that look
like over-engineering are each load-bearing and each gets a test:

| clause | why it exists | test |
|---|---|---|
| `MIN_SET_SIZE = 3` | one result cannot be judged as a set | `a_two_result_set_is_never_judged` |
| script filtering | a Latin query cannot be judged against Chinese results | `a_query_in_a_script_the_set_does_not_use_is_not_counted` |
| unspaced bigrams | Han, kana, Hangul and Thai have no word boundaries | `han_text_is_matched_on_bigrams` |
| six-language stopwords | "how to" in any language is not evidence | `stopwords_do_not_count_as_touching` |
| one-slip tolerance | engines silently correct typos | `a_one_letter_slip_still_touches` |
| numeronyms | `k8s` means kubernetes and neither contains the other | `a_numeronym_matches_its_expansion` |
| URL as text | the answer is often in the path, not the snippet | `the_url_is_part_of_the_text` |
| hyphen joining | `en-US` in a title also matches `enUS` | `a_hyphenated_compound_also_matches_joined` |
| top-three exemption | fuzzy engines pair exact hits with a junk tail | `a_top_three_hit_keeps_the_whole_set` |
| 20% share | "a few relevant results" is not "an irrelevant set" | `one_relevant_result_in_ten_is_off_query` |

The typo rule has one asymmetry the reference explains and this keeps: a **substituted**
letter usually makes a different word (`react`/`reach`, `spring`/`string`), so only
insertion, deletion and adjacent transposition count as a slip. Editing by substitution is
what turns a fuzzy matcher into a liar.

## D3 — the per-result guard stays, for a different question

`score::is_off_query` is still what `is_decoy` uses to decide whether an engine answered
with ten unrelated pages and should be asked again. That question is per-result by nature
— "is *any* of this about the query" — and asking it about a set would be circular: the
set guard's whole job is to decide what the set means.

So there are two functions, and the difference is documented in both, because a future
reader finding two similar-looking predicates will otherwise delete one.

## D4 — dropping the whole set is the point

When an engine's set fails, its results are discarded entirely rather than trimmed to the
relevant ones. That looks wasteful and it is deliberate: a set that fails the coherence
test is evidence that the engine answered a different question, and the two relevant
results inside it are as likely to be coincidences as answers. The reference measured
this, and it is why the failure is reported as `off_query` rather than as a partial answer.

## D5 — the reference contradicts itself here, and the measurement chose

The reference's `guardOffQuery` replaces an off-query engine's results with `[]`:

```ts
o.ok && isOffQuerySet(query, o.results) ? { ...o, ok: false, results: [], offQuery: true } : o
```

But its *output* does not always obey that. One observed run of
`error[E0499] cannot borrow as mutable` reported `partial` with two results whose own
telemetry said `bing error n=10 off_query` and `wikipedia error n=0 off_query` — every
engine flagged, results still delivered. The guard is applied to the copy the telemetry
reads, and fusion has already taken the results.

So both readings are defensible from the source, and the only way to choose is to measure
both. Keeping the flagged results (the reading that looks kinder, and that the output
supported) gave **6 of 19** agreement. Clearing them gave **12 of 19**. The stable
behaviour is clearing, so this port clears, and the code comment records that the kinder
alternative was tried and measured worse — otherwise it will be proposed again as an
improvement.

## D6 — two real bugs found on the way, both in the retry path

Neither was visible from the outside until the set guard existed to compare against:

1. **`is_decoy` was asking the per-result question.** An engine answering ten real Stack
   Overflow pages about a borrow error was judged a decoy — none of the ten repeated the
   literal query text — so the adapter re-requested, got an empty page, and *replaced* the
   good set with it. It now asks the set question, which is the same one the orchestrator
   asks, and the two can no longer disagree.
2. **The retry returned the last attempt, not the better one.** Attempt one: ten results.
   Attempt two: zero. The adapter returned zero. It now keeps whichever attempt had more
   results when neither is clean, and returns the first clean one immediately.

## Measured after

`parity live --repeat 3`: **12 agreed of 19**, up from 10.

The seven remaining are one shape, and it is not the guard: whichever side received a
usable SERP has results and the other does not. `e02` has the reference `partial` (its Bing
answered) against the port `failed/off_query` (the port's Bing served a decoy), and `g03`,
`e01`, `r02` are the same story with the sides reversed. The guard fires correctly on both
sides; what it is judging is different because the two requests did not get the same page.

That is the residual this egress has, and it is the same residual `m1a` identified. It is
not closable by any rule about what a set means.

## Risks

| risk | mitigation |
|---|---|
| the port now keeps sets it used to drop, including junk | that is the requirement: the reference's rule is the definition of "coherent enough", and the junk it admits is what the score floor removes once reranking exists |
| a per-set drop throws away two genuinely good results | measured as the lesser evil by the reference, and the whitelist clause (top-three) already protects the common shape |
| porting 240 lines of matching heuristics invites drift | every clause has a test named after it, and the fixtures are the reference's own documentation |
