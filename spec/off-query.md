# Off-query sets

An engine sometimes answers a different question than the one it was asked — a proxy page, a
captcha, a locale miss, a spelling it decided to correct. Ranking those results as if they were
answers pushes them into the fused list on the strength of their position alone. This document
describes the test that removes them **before** ranking, and the reasons it abstains.

It judges a **set**, not a result. The per-result question ("is this one page about the query?")
is a different question asked by the decoy check, and the two are not interchangeable: a set-level
test that has been applied per result discards a page that answers the query in different words.
The set test is therefore allowed to be crude about any single result and is only allowed to fire
when the set as a whole is incoherent.

## The answer

`is_off_query_set(query, results) -> bool`, true when the set should be dropped.

The implementation must never raise: every rule below is a predicate over strings.

## Abstentions

Each of these returns `false` — the set is kept — before any matching happens:

| condition | why |
|---|---|
| fewer than 3 results | a set that small cannot be judged; two pages prove nothing about the engine |
| the query has no usable tokens | nothing to judge by |
| every query token is written in a script the set never shows, and at least one token is Latin | a cross-language answer. `sqlite 数据库` against Chinese pages is a legitimate answer, and the Latin half cannot be judged |
| any of the first three results touches the query | fuzzy engines pair a handful of exact hits with a junk tail, and the hits are the answer |

The third rule has one exception, and it is the point of the rule: a query written **entirely** in
non-Latin scripts, answered by a set showing none of them, is incoherent and is dropped. There is
nothing to translate in that case — the engine ignored the language it was given.

URLs are excluded from the script test. A Latin URL says nothing about the language of the page,
and `https://例え.jp/` says nothing about the language of the token either.

## Tokens

A query is cut into tokens, in this order, over the first 1024 characters only (a query pasted
with a page body must not be tokenised in full). Order is preserved and duplicates are dropped.

1. **Symbol-bearing names** are taken before any splitting: a run of lowercase letters and digits
   followed by `++` or `#`, and the literal `.net`. Splitting `c++` into `c` yields a token that
   matches everything, and the symbol is the name.
2. `.net` is only a name when it does not follow a letter or digit. In `nuget.net` it is a domain
   and is dropped.
3. The remainder is split on anything that is not a letter, a digit, a combining mark or `ー`.
4. Each piece is further split into **runs** of unspaced-script characters and runs of everything
   else. The unspaced scripts are those written without word spaces — Han, Hiragana, Katakana,
   Hangul, Thai, Lao, Khmer, Myanmar — plus U+30FC.
5. A run in an unspaced script contributes **character bigrams**, and also the single character
   when the run is one character long and is not Hangul. Han characters carry meaning alone; a lone
   Hangul syllable is a fragment of a word, not a word.
6. Any other run contributes itself as one token when it is at least two characters and is not a
   stopword.
7. Finally, if any token is longer than two characters, every one- and two-character token is
   dropped, except tokens in an unspaced script. `os` and `js` match almost anything; they are
   only allowed to be the whole of a query's evidence when there is nothing better.

## Normalisation

Both the query and the page text are folded the same way, so a comparison never fails on case or
a diacritic:

- Compatibility-normalise (NFKC), lowercase, and replace `ß` with `ss` and `ı` with `i`.
- For Latin, Greek and Cyrillic, decompose (NFD) and drop combining marks. `Café` is `cafe`.
- For Arabic and Hebrew, drop the optional marks: harakat, tatweel and niqqud are omitted in
  ordinary writing.
- Arabic alef variants (`أ`, `إ`, `آ`, `ٱ`) are written as bare alef.
- Marks in every other script are **kept**. Vowel signs in Devanagari, tone marks in Thai and
  dakuten in kana change the word and are not decoration.

## Matching a token

A token touches a text when the first rule that applies says so:

1. A token in an unspaced script matches as a **substring**. Its bigrams were formed from
   adjacent characters and are not words.
2. A token equal to one of the text's words matches.
3. A **numeronym** — a letter, a count of at least 5, and a letter — matches a word whose length is
   the count plus two and whose first and last characters are those letters. `k8s` matches
   `kubernetes`; `e2e` (count 2) does not expand, because it is an ordinary abbreviation and not a
   contraction of a longer word.
4. A short Latin token — one to three letters — matches **nothing further**. It was already
   rejected as a substring by rule 2, and that is correct: `new` must not match `news`.
5. A token found anywhere in the text matches. This catches compounds and inflections.
6. Otherwise a **typo** may still match, and only for a token of at least 5 characters containing
   no digit — engines silently correct spellings, and a number is never a misspelling of another
   number. The first character must be equal: it slips rarely, and the rule is cheap to apply.
   - At least 9 characters: optimal string alignment distance at most 2.
   - Below 9: exactly one insertion, deletion or adjacent transposition. A **substitution is not a
     slip** — `react`/`reach` and `spring`/`string` are different words.

The text a token is matched against is the page title, its snippet and its URL, normalised, plus
the title-and-snippet text with hyphens between letters removed, so `en-US` also offers `enUS`.
The URL contributes only after its scheme and a leading `www.` are removed and its percent
escapes are decoded — the scheme is on every URL, and a query containing `http` must not touch
every result.

## The judgement

A result is relevant when any token touches its text. The set is off-query when the share of
relevant results is **below 0.2**. One relevant page in ten is not an answer; one in five is
enough to keep the set, because a set that is a fifth on-topic came from the right engine.

## Acceptance

| pin | means |
|---|---|
| two results are never judged | `MIN_SET_SIZE` is 3 |
| four unrelated pages for `rust borrow checker` are dropped | the share test |
| a top-three hit keeps a five-result set with one hit | the top-three abstention |
| one relevant page at position 5 of 10 is still dropped | position matters only inside the top three |
| three untitled pages with `ownership` only in the URL are kept | the URL is part of the text |
| `enUS` touches `en-US` | hyphen folding |
| `javascirpt` touches `javascript scopes` | one-slip tolerance |
| `react` does not touch `reach` | substitution is not a slip |
| `k8s` touches `kubernetes` | numeronym expansion |
| `how to sqlite` against three `How to…` pages is dropped | stopwords are not evidence |
| `数据库` touches `数据库连接池` | bigrams |
| `sqlite 数据库` against Chinese pages is kept | the script abstention |
| `数据库 连接池` against Latin pages is dropped | the all-non-Latin exception |
| `new os` against `news`, `newspaper`, `most read` is dropped | short tokens only as whole words |
| `cafe` touches `Café` | diacritic folding |

## Not covered

- **The curated stopword list is expression, not idea.** The specific 183 entries are a chosen
  set, and this project has not found a permissively licensed substitute covering the same six
  languages (see `PROVENANCE.md`). The logic below is specified here; the vocabulary is a data
  table.
- **Ranking quality.** This test decides whether a set survives, not where its members land.
