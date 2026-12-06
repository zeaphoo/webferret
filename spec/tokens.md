# Token budgets

A caller may cap how much text a tool returns, in tokens. Three operations are specified here:
counting, truncating one string, and spending one budget across several items.

Every rule below is observable from the captured responses in `parity/golden/` and from the tool's
public description. None of it requires knowing how any particular implementation does it.

## 1. What a token is

A **cl100k-base BPE token** — the tokenizer OpenAI's models use, published as a data file. Not a
character count, not a word count.

The consequence worth stating: a budget of 1000 tokens is roughly 750 English words of prose but
considerably fewer of markdown, because table pipes and link syntax are expensive. An implementation
that estimates at four characters per token is wrong by about a third on a table-heavy page.

Tokens are counted on **UTF-8 text after the tool has produced it**. Nothing is pre-tokenized.

## 2. Truncating one string

`truncate(text, max_tokens) -> String`

1. If the text already fits, return it unchanged. No marker, no whitespace change.
2. Otherwise reserve the marker's length first: the head is `max_tokens − 6` tokens, because the
   marker itself costs 6 cl100k tokens. Decode that head back to text.
3. Find the **last occurrence** of each structural boundary **inside the head**:

   | candidate | matched on |
   |---|---|
   | sentence end | the last `. `, `.\n`, `? ` or `! ` |
   | paragraph break | the last `\n\n` |
   | heading start | the last `\n#` |

4. Take the **sentence end first**, then the paragraph break, then the heading — but only if that
   boundary sits **past 70% of the head's length** (measured in characters). A boundary earlier than
   that is rejected: cutting at 30% would throw away most of what the caller paid for in order to be
   tidy.
5. If none qualifies, **hard-cut at the head** — the full budget minus the marker.

The marker is exactly:

```
\n\n[... content truncated]
```

Two leading newlines, included. A truncated result therefore never exceeds `max_tokens`, and the
marker is always present when a cut happened.

A `max_tokens` of zero is the degenerate case: the result is the marker with surrounding whitespace
trimmed, i.e. `[... content truncated]`.

## 3. Spending one budget across several items

`spend_budget(items, max_tokens) -> items`

Used by every multi-item tool (search results, crawl pages, evidence lists, source bodies).

* Walk the items **in the order given**. Order is the caller's ranking and is never re-sorted.
* For each item with non-empty body text: take the remaining budget, truncate that body (§2), emit
  it, subtract what was emitted.
* When the remaining budget reaches zero: **the item's body is emptied**, not dropped, and not
  partially emitted. Its other fields (url, title, metadata) remain.
* Items whose body was already empty are skipped without consuming budget.

Two consequences that callers depend on:

* a result list keeps its length when the budget runs out, so an index into `results[]` stays valid;
* an empty body means "the budget did not reach this item", never "this page had no content". An
  implementation that conflates the two loses information a caller needs.

### Per-item floors: not part of this contract

There is a variant of the aggregate rule in which a tool passes a **floor** — once the shared budget
is exhausted, an item that has a body still emits at least the floor's worth rather than being
emptied, so a late page with real content is not starved by an early one.

**It is deliberately absent here.** No capture exercises it, so its exact interaction with the
truncation boundary is unverified, and a specification that describes an unverified rule invites two
implementations to disagree while both claim conformance. An implementation must not invent one. If
a future capture pins it, it will be specified with the same evidence standard as the rest of this
document.

## 4. What is not specified

* Which tokenizer library to use, or whether to load the vocabulary from a file or embed it.
* How to cache counts.
* Whether the marker is localized. It is not: the marker is part of the wire format in the captures,
  and a translated marker would not match.

## 5. How to check an implementation

Honest statement first: **no capture exercises `max_tokens_out`**. The 143 one-shot CLI captures
were taken without it, and the only `max_tokens_out` occurrence in `parity/golden/` is the OpenAPI
document describing the parameter. So this section is a weaker kind of evidence than the rest of the
specification set, and it is labelled as such.

What exists instead:

* `fetch`'s `max_chars` captures pin the **hard-cut** path and show the exact marker bytes;
* the tokenizer is checkable independently: encode a fixed English sentence and a markdown table and
  compare token counts against any published cl100k implementation (the two differ only around
  whitespace pretokenization, and by ≤1 token on the reference's own output);
* the fixture that would exercise this — a `search` or `crawl` run with `max_tokens_out` — is worth
  capturing from a live reference before trusting any implementation of §3.

An implementation is conformant when, for the same input, its output equals the reference's
token-for-token, **except** where §4 says it may differ.
