# Token budgets

`max_tokens_out` is a promise: the caller asked for at most N tokens and gets at most N. Two
operations keep it — measuring a text, and cutting one.

## Why a real tokenizer

A "four characters per token" estimate is wrong by a third on markdown: links, punctuation and code
fences tokenize far denser than prose. Using it would mean `--max-tokens-out 8000` quietly delivering
5,000 — the kind of silent shortfall this project keeps refusing. The cl100k vocabulary is compiled in
and the counts are real.

The tokenizer is one implementation of cl100k, not the reference's. On the reference's own truncated
output the two disagree by one token in 42 — a pretokenizer difference around whitespace runs. So a cut
can land one token earlier or later than the reference's; the *shape* of the cut is the same algorithm,
and the comparison fixture for `cache --max-tokens-out` is checked for structure rather than byte
equality for exactly this reason.

## Measuring

An empty text is zero tokens. Everything else is the encoded length.

## Cutting

`truncate_by_tokens(text, max)`:

1. If `max` is 0, the whole body is the marker — there is no room for content.
2. If the text already fits, it is returned unchanged, byte for byte.
3. Otherwise the budget less the marker's own six tokens is decoded back to text. **The budget covers
   the marker**: a truncated body reports at most `max` tokens *including* `[... content truncated]`,
   because a caller who counts words does not care which part is the apology.
4. A boundary is preferred over a hard cut, in this order and each accepted only if it falls in the
   **last 30%** of that head:
   - the last sentence end (`.`, `?`, `!` followed by a space or newline),
   - the last blank line (a paragraph break),
   - the last heading (`\n#`).
5. Nothing suitable, or a boundary in the first 70%: a hard cut, with the marker.

The 70% rule is the interesting one. A cut at 30% of the budget would throw away most of what the
caller paid for in order to be tidy, so a *tidy* cut in the first third loses to a hard one. Tidiness
is worth less than content.

**The threshold is measured in the same units as the offsets.** Both are bytes of the decoded head. A
character count compared against byte offsets would make the rule more permissive for non-ASCII text —
a CJK sentence end at 40% of the characters would pass a 70% test expressed in bytes — so the two are
the same unit by construction, and a test with non-ASCII text pins it.

## Where the budget is spent

| tool | the budget covers |
|---|---|
| `cache` | the returned page bodies, spent from the front; bodies past it are emptied |
| `search` | page text: `evidence[].excerpt` and, with `include_full_markdown`, `results[].markdown_content` |
| `fetch` | `markdown` |
| `crawl` | every `pages[].markdown`, in order; a page past it keeps URL and title with an empty body |
| `extract` | the `data` value: trailing table rows, selector matches, or JSON-LD blocks are dropped |

The JSON envelope is never counted: keys, URLs and titles are what a caller needs in order to ask
for a body that did not fit. This is the same rule `cache` has always had, now shared.

## Spending one budget across rows

Bodies are spent in order. A body that does not fit in what is left is **emptied, never dropped**: the
caller still sees the row's URL and title, which is how they know to ask for that page specifically.
Rows with no body are skipped rather than consuming anything.

## Acceptance

| pin | means |
|---|---|
| an empty text is 0 tokens and a short text is unchanged | measuring, and the no-op cut |
| a zero budget returns the marker alone | the degenerate case |
| a cut prefers a sentence end in the last third and the result fits | the preference |
| a boundary in the first third loses to a hard cut | the 70% rule |
| the cut falls back to a paragraph then a heading | the order |
| every budget in 10, 25, 50, 500 produces at most that many tokens | the upper bound |
| a non-ASCII body obeys the same 70% rule | one unit for offsets and threshold |
| bodies past the budget are emptied and the rows stay | the aggregate |
