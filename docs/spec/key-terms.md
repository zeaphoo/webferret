# Key terms: turning a document or a concept into a search query

Two callers need this and they need the same rules:

- `find-similar` turns the seed document into a full-text query over the cache.
- The concept form turns a caller's phrase into the same kind of query.

A full-text query is an **OR** of the terms, so the list's tail is the risk: twenty weak words turn
"pages about X" into "pages containing any word from paragraph three". Hence the priorities and the
cap.

## Terms from a document

Four sources, in this order, each tokenised the same way:

1. the title
2. headings — `#`, `##` and `###` lines
3. bold phrases — `**like this**`
4. the opening paragraph — the first non-empty line that is neither a heading nor a fence, cut at
   200 characters

Then: drop words of one character, drop stopwords, drop repeats, and keep the first twenty. First
seen wins, so the title's words are the ones that survive the cap.

A document with an empty body and an empty title yields no terms at all.

## Terms from a concept

The same tokenisation and the same filters over the caller's phrase, with no document sources and no
one-character exclusion (a concept is a phrase, not prose). Also capped at twenty.

## Tokenisation

Markup is not words. Before splitting, these are removed:

- URLs (`http…` / `https…` to the next space or `)`)
- fenced code blocks, including the fence
- inline code
- leading `#` heading markers
- emphasis markers (`*`, `**`, `***`, `_`, `__`, `___`)

The remainder is lowercased and split on everything that is not an ASCII letter, digit or hyphen.
A piece is kept when it is longer than one byte and contains at least one ASCII letter. Hyphens
survive because `sqlite-vec` and `en-US` are single terms to a search index; nothing else does.

The stopword list is a curated 118-word English set. It is data, not logic, and is kept as a fixed
table rather than swapped for another list.

## The expression

Terms are OR-ed with ` OR `, and each term has `'`, `"`, `(` and `)` removed first, because those
four characters are FTS5 syntax and a term containing one would either parse differently or not at
all. A term that becomes empty after that is dropped.

An empty term list yields an **empty string**, and the caller must read that as "no query" rather
than "match everything". `find-similar` uses exactly that: no terms means the cache leg is skipped,
not that the whole cache is a match.

## Acceptance

| pin | means |
|---|---|
| a title's words come first | priority 1 |
| `how to use the tokio runtime` yields `tokio` and `runtime`, not `how` or `the` | stopwords |
| a fenced code block contributes no `rust`; `# Heading` and `**real**` do | markup removal |
| a URL contributes neither `example` nor `com` | URL removal |
| sixty generated terms are capped and unique | the cap and the dedup |
| `a(b` → `ab`, `c"d` → `cd`, `[]` → `""` | quoting-character removal, and the empty case |
| empty content and empty title yield nothing | the abstention |
