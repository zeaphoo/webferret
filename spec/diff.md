# Diffing

Two texts in, one of three shapes out. A diff is a pure function of its inputs — no network, no
clock, no locale.

Everything below is pinned by the six captures under `testdata/snapshots/diff/`. Where a rule is stated
without a capture behind it, it says so.

## 1. Inputs

* `old`, `new` — arbitrary UTF-8 text, possibly empty.
* `output` — `unified` (default), `hunks`, or `summary`.
* `granularity` — `line` (default) or `word`.

Both texts are split into lines on `\n`. A trailing newline does not create a final empty line; an
empty input is zero lines, not one.

## 2. The edit script

Compute a **longest common subsequence** over the two line sequences, then walk it to produce four
kinds of step: `keep`, `remove`, `add`, `modify`.

Two rules make the output reproducible, and both are pinned by captures:

**Order within a run.** When lines are both removed and added at the same position, all removals come
first, then all insertions. This is the order a unified diff reader expects and the order the
captures show (`-line two` then `+line TWO`).

**Pairing.** Within one run of removals followed by insertions, pair the first removal with the first
insertion, the second with the second, and so on, up to the shorter of the two. Each pair becomes one
`modify` step; anything left over stays `remove` or `add`.

  * Capture `d01`: one removed, one added → **one** `modify`, and `removed_lines`/`added_lines` both
    stay 0 for that pair.
  * Capture `d04`: one removed, two added → one `modify` plus **one** `add`. So `modified_lines: 1`,
    `added_lines: 2` — the second added line is not a pair, and the pair itself does not count as an
    added line. (The count is 2 because the new text contributes two lines beyond the pair.)

## 3. The summary

Always present, for all three shapes.

| field | rule |
|---|---|
| `added_lines` | count of unpaired `add` steps |
| `removed_lines` | count of unpaired `remove` steps |
| `modified_lines` | count of `modify` steps (pairs) |
| `total_changed_chars` | sum of the **character** counts of both sides of every changed step: the removed text and the added text, for `modify`, `remove` and `add` alike |

`total_changed_chars` counts **both sides** of a modification. That is checkable arithmetically:

* `d01`: `line two` (8) + `line TWO` (8) + `line four` (9) = **25**
* `d03`: `first line` (10) + `second line` (11) = **21**
* `d05`: 43 + 43 = **86**
* `d06`: `remove me` (9) = **9**
* `d04`: `Intro paragraph.` (16) + `Intro paragraph changed.` (24) + an empty added line (0) +
  `\nA new closing paragraph.` (24) = **64**

Characters are counted **per line, without its terminator**: `d04`'s additions are the empty line
(0) and `A new closing paragraph.` (24), and a trailing newline is not part of any line. This is why
the arithmetic is worth spelling out — it is the one place where a plausible reading (count the
joined hunk text) gives the right total for the wrong reason.

## 4. `changed`

`false` when both inputs are equal, otherwise `true`.

When `false`:

* `summary` is present with every field `0`;
* the shape's own field is **absent**, not empty — a `unified` result carries no `unified_diff` key
  at all (capture `d02`). A caller distinguishes "no change" from "changed to nothing" by the key's
  presence, so an empty string would be a different answer.

## 5. `unified`

```
--- old
+++ new
@@ -<old_start>,<old_count> +<new_start>,<new_count> @@
 <line>
-<line>
+<line>
```

* The two header lines are literal `--- old` and `+++ new`. They are labels, not file names.
* Hunk headers carry **1-based** start line numbers and counts. An empty side is
  `-1,0` (capture `d03`: adding to empty text gives `@@ -1,0 +1,2 @@`).
* Context: **2 lines** on each side of an edit run.
* Two edit runs separated by **more than 4** unchanged lines become separate hunks. 4 or fewer are
  merged into one hunk, so a reader never sees two hunks separated by one or two lines of context.
* Body lines are prefixed with a single space (context), `-` (removed) or `+` (added). A modification
  emits its removal and then its addition.
* Nothing is emitted for a `keep` outside the context window.
* No trailing newline after the last line.

**Granularity does not change the unified diff.** Capture `d05` asks for `--granularity=word` and the
unified output is still whole lines. Word granularity affects `hunks` only (§6). This is worth
stating because it is the opposite of what "word diff" usually implies: the unified rendering is a
line-oriented format, and emitting token fragments into it would produce a patch no tool can apply.

## 6. `hunks`

An array of `{before, after, change_type}` where `change_type` is `added`, `removed` or `modified`.

Hunks are built **per section**: the text is cut at heading boundaries (a line starting with `#`),
and each section's edit runs become hunks within that section. This is the only shape that uses
sections, and it is why `granularity: section` is a separate question from this one.

* `modified` — `before` and `after` both present, the paired texts.
* `added` — `before` is the empty string, `after` is the added lines **joined with `\n`**. An
  insertion whose lines include a blank one therefore renders with a leading newline: capture `d04`
  adds the two lines `""` and `"A new closing paragraph."`, and their join is
  `"\nA new closing paragraph."`.
* `removed` — the mirror image.

Text is emitted as it appears in the input, not re-wrapped or trimmed.

## 7. `summary`

`{changed, summary}` and nothing else — capture `d06`. The absence of `unified_diff` here is the
point of the shape: a caller that only wants to know whether and how much something moved does not
pay for the text.

## 8. Not specified here

* **`granularity: section`.** It is a recognized value that is refused by name; no capture pins its
  output, so no behaviour is specified.
* **The `cache --check-changes` summary string.** That is a different function with different
  arithmetic (a global `min(removed, added)`), specified in `cache.md` when it exists.
* **Whitespace-only changes.** No capture exercises them; an implementation may treat them as
  `keep` or as `modify` and both would be conformant today. If a capture pins it, this section
  becomes a rule.

## 9. How to check an implementation

`testdata/snapshots/diff/` holds six captures: a modified line plus an addition, an identical pair, a
diff from empty, section hunks, word granularity on one line, and a removal with the summary shape.
Conformance is byte equality of the serialized result.

The identical-pair capture (`d02`) is the one that catches the most implementations: it asserts the
absence of `unified_diff`, not an empty one.
