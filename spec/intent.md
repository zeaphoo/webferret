# Query intent: which engine pool answers

Before any engine is chosen, a query is classified into one of six verticals. The vertical decides
which engines are dispatched, so a misclassification is not a tuning nit — it replaces the whole
engine set. Two compatibility disagreements early in this project were exactly that.

## The classification order

The order **is** the algorithm. Each rule is tried in turn and the first match wins:

| # | condition | vertical |
|---|---|---|
| 1 | a caller-supplied vertical | that vertical |
| 2 | an empty query | `general`, and no date hint |
| 3 | a paper signal | `papers` |
| 4 | a hard code signal, **or** a language name *and* a how-to verb | `code` |
| 5 | a docs phrase, or the word *learn*, **and** no error token | `docs` |
| 6 | a news word, **or** a caller date bound, **or** a parsed date hint | `news` |
| 7 | otherwise | `general` |

Three consequences, each of which has a test:

- **`papers` beats everything.** `github paper citation doi` is `papers`: a citation signal means
  the caller wants literature even when they also named a code host.
- **A language name alone is not code.** `rust` is `general`; `rust error handling` is `code`. The
  rule is a pair, because "rust" is a topic and "python debug segfault" is a task.
- **An error token suppresses `docs` but does not promote `code`.** `ENOENT api reference` is
  `general`, not `docs` — a debugging query should reach issue trackers, not a manual. It is also
  not `code`: the token is a symptom, not a request for example code. `TypeError guide` *is* `code`,
  because `TypeError` is also a hard code signal and rule 4 runs before rule 5.

A bare year is not a news word. `vector database choice 2026` is `general`. A year becomes news only
through a date form the parser recognises (`rust in 2024`), a news word, or a caller bound. A year
is a date; a word has to ask for something recent.

## Error tokens

Two different questions, deliberately answered by two different patterns:

- **Strict** — used for routing. A token is error-shaped only if it is an errno (`EACCES`), an
  upper-case underscored constant (`ERR_PNPM_OUTDATED_LOCKFILE`, `HTTP_500`), an upper-case word
  followed by a number (`SQLSTATE 23505`, `HTTP 404`), or a CamelCase class ending in `Error`,
  `Exception` or `Warning` (`TypeError`, `NullPointerException`).
- **Broad** — used for quoting an atom into the engine query, never for routing. Any all-caps run of
  five or more characters, or the CamelCase error-class family. Quoting `HTTPS` as one atom is
  harmless; treating it as an error is not. A broad rule once routed "HTTPS certificate renewal" to
  a debugging pool, and this is why the strict predicate exists.

The quoted atoms keep their order and their original case.

## Date hints

A query can ask for a date range. Recognised forms, tried in this order, first match wins:

| form | meaning |
|---|---|
| `between A and B` | `A-01-01` .. `B-12-31`, inclusive |
| `from A to B` | the same |
| `since Y`, `in Y`, `after Y`, `starting Y` | from `Y-01-01` |
| `before Y` | to `(Y-1)-12-31` |
| `last N days`/`weeks`/`months`/`years` | `N` units back from now, to open |
| `past N …` | the same |
| `today` | today, both ends |
| `yesterday` | the previous day, both ends |
| `this week` | seven days back from now |
| `this month` | thirty days back from now |
| `this year` | January 1 of the current year |

Rules that shape the answers:

- **A range is read before a single year.** `between 2020 and 2023` must not be read as `in 2020`
  followed by a stray `2023`.
- **A range must be a range.** Reversed (`between 2023 and 2020`) and out-of-window
  (`since 1800`) forms produce **no hint at all**, rather than a partially-usable one. Both ends are
  checked against 1990..=2099.
- **A month is thirty days and a year is 365.** These are bounds for a search window, not calendar
  arithmetic: a caller asking for "the last year" wants a window, and a window that is one day short
  in a leap year is not a defect worth a calendar crate.
- **The clock is injected.** Every entry point takes the current time as an argument, so `last 3
  days` is testable and does not depend on the day the test runs.
- The date part of the hint is always UTC and always `YYYY-MM-DD`, since that is what engines accept.

## The caller's date bound

A caller who sets `from` or `to` — independently of whether the query text says anything about time
— has bound the result set by date. That is rule 6's third clause, and it means such a query routes
to the news pool even when the text is neutral. Ignoring it makes the caller's date filter a
post-filter over a pool chosen as if no date had been given.

## Acceptance

| pin | means |
|---|---|
| six ordinary queries stay `general` | no rule fires on a topic phrase |
| `arxiv`, `doi`, `preprint` are `papers`, even beside `github` | rule 3 precedes rule 4 |
| `github actions cache`, `stack overflow …`, `traceback …` are `code` | the hard signals |
| `rust` and `rust release notes` are `general`; `rust error handling` is `code` | the language/verb pair |
| `tokio tutorial`, `stripe api reference`, `getting started …` are `docs` | the docs phrases |
| `ENOENT api reference` and `SQLSTATE 23505 duplicate key` are `general`; `TypeError guide` is `code` | suppression, and the order that keeps a hard code signal |
| `latest …`, `breaking changes this week`, `rust in 2024` are `news`; `vector database choice 2026` and `rust release notes 2024` are `general` | news words and date forms, but not bare years |
| a caller vertical wins over every rule | rule 1 |
| `HTTPS`, `README`, `GRAPHQL`, `OAUTH2` are not error tokens; `EACCES`, `HTTP_500`, `SQLSTATE 23505`, `TypeError` are | the strict predicate |
| `fix ERR_MODULE_NOT_FOUND in node` quotes exactly `ERR_MODULE_NOT_FOUND`; `HTTPS setup` quotes `HTTPS` | the broad family |
| `between 2020 and 2023` → `2020-01-01`/`2023-12-31`; `before 2021` → to `2020-12-31` | ranges, both single-sided forms |
| `between 2023 and 2020` and `since 1800` → no hint | a range must be a range |
| `last 3 days` at 2026-06-15 → `2026-06-12` | the injected clock |
| `today`, `yesterday`, `this week`, `this year` | the day forms |
| a query with a date hint routes to `news` | rule 6 |
