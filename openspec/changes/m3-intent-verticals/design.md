# Design

## D1 — the router is ported, not approximated

The existing `intent.rs` was written to be conservative ("the bar for leaving `general`
is a strong signal"), which is a defensible engineering position and the wrong one for a
port: the reference's thresholds are what decide which pool answers, and every deviation
is a whole engine set.

Four specific differences, all corrected by porting:

| query | reference | this port before | why it mattered |
|---|---|---|---|
| `SQLSTATE 23505 duplicate key` | `general` | `code` | an error token is not a code signal in the reference; it only suppresses `docs` |
| `latest rust release notes` | `news` | `general` | `latest` is a news word; the port had no news branch with engines behind it |
| `rust error handling` | `code` | `general` | `rust` is a language token and `error` is a how-to verb — both required together |
| `how does TLS 1.3 handshake work` | `general` | `general` | agreed, and kept as a test so a broader rule cannot start routing it |

The regex families are copied in the reference's order (`papers`, hard `code`, language
plus verb, `docs` suppressed by an error token, `news`, else `general`) because the order
*is* the precedence: `paper` inside an error query wins, `code` inside a docs query wins,
and an error token inside a docs query routes to `general` rather than to `code`.

`parse_date_hint` is ported with all fifteen forms and an injectable clock, because
relative dates are the one part that cannot be tested without one.

## D2 — the error-token split is load-bearing, so both halves are tests

The reference has two predicates over the same subject and says why: quoting a benign
ALL-CAPS acronym is harmless, but *acting* on one misroutes a query.

- **Broad** (`extract_error_tokens`): any ALL-CAPS run of five or more, or a PascalCase
  `*Error`/`*Exception`/`*Warning`. Used later, for quoting, by `m3b`.
- **Strict** (`query_has_error_token`): errno `E`-codes, underscore-bearing all-caps,
  all-caps adjacent to a number, or an error class name. Used now, to suppress `docs`.

`HTTPS`, `README`, `NGINX`, `GRAPHQL`, `OAUTH2`, `SQLITE` must be strict-false and
broad-true. That is one test per word, and it is the test that would have caught the
reference's own documented incident.

## D3 — pools are data, and the shape of that data is the parity claim

A vertical is a list of `EngineEntry` with weight, quality and `optIn`. Four decisions
reproduce the reference exactly:

- `general` stays Bing + DuckDuckGo + Wikipedia with weights 1.0 / 1.0 / 0.6. `mojeek`,
  `marginalia` and `mwmbl` are `optIn`, which is why a default general query dispatches
  three engines and not six.
- `docs` is MDN 1.2, DevDocs 0.8, then Bing and DuckDuckGo at 0.7 marked *secondary* —
  a secondary engine's results join fusion but cannot outvote the vertical's own.
- `news` prefers its three own engines and falls back to the same general two.
- `papers` is arXiv 1.1, Semantic Scholar 1.0, then OpenAlex 0.8, DBLP 0.7 and OpenReview
  0.6 as secondaries.

The `secondary` flag is modelled rather than dropped. It is not decoration: it is what
stops a general engine's brand-collision answers from dominating a vertical whose own
engines returned the right pages.

## D4 — one roster, selected per request, not six services

`SearchService` keeps one flat list of `EngineEntry`s, each tagged with the verticals it
belongs to, and `select_engines` filters by the resolved vertical plus the caller's
`--engines` allowlist. Six separate services would duplicate the ledger, the budgets and
the cache, and would make "the same engine in two verticals" two health records.

The ledger stays keyed by engine name, so `mdn` resting after a 429 rests it in both
`code` and `docs` — which is what an origin-level rate limit means.

## D5 — every engine gets a payload test, none gets a network test

Thirteen engines cannot be verified against live APIs in a suite that must pass offline,
and a test that runs when the network happens to work is worse than no test. Each
engine instead parses a recorded-shape payload — the smallest document that exercises its
field mapping — and the *live* behaviour is measured once, by `parity live`.

Two engines carry a rule that is easy to get wrong and so is called out here:

- **arXiv returns Atom XML**, not JSON, and its `id` field is the paper URL.
- **DBLP nests results four levels deep** (`result.hits.hit[]`) and returns a single
  object instead of an array when there is one hit. Both shapes are tested; the second
  is the classic silent-empty.

## What the work found

Four things the reference's source said that its own comments did not, all caught by
running the port against it rather than by reading carefully:

1. **`bing_news`, not `bing-news`.** `bing-news.ts` declares `name = 'bing_news'`, and the
   name is what every comparison sees. The pool had the hyphenated form, so the news
   vertical would have dispatched three engines instead of four and `t01` would have kept
   failing for a reason no error message would have explained.
2. **`github-code` is token-gated.** `code.ts` only pushes it when a GitHub token is
   configured, and its own comment explains why (unauthenticated code search is rejected,
   not merely limited). So the reference's token-free `code` pool is five engines, and a
   port that included a sixth would have been wrong in exactly the direction that looks
   like thoroughness.
3. **The real weights are not the intuitive ones.** In `code`, MDN and crates.io are both
   0.3 and secondary; DuckDuckGo at 0.8 outranks them. Reading the pool as "the domain
   experts lead" would have produced a fusion that disagreed on every ranked list.
4. **A pool can name an engine that does not exist.** Adding `bing_news` to the pool
   before wiring its adapter dispatched three engines and reported nothing wrong. The
   `every_pooled_engine_has_an_adapter` test exists because of that, and
   `DECLARED_NOT_BUILT` exists so the gap is visible instead of latent.

## D6 — what is left, and why none of it is routing

`parity live --repeat 3`: **10 agreed of 19**, from 6. The nine that still disagree are
in three groups, and none of them is the classifier:

| group | count | what it is |
|---|---|---|
| reference `failed/off_query`, port `partial` with results | 5 | the reference being served decoy SERPs; the port gets real ones for the same query in the same minute |
| both `failed`, different reason | 3 | the port says `some_engines_failed` where the reference says `off_query` for the same zero-result outcome — a labelling defect, not a routing one |
| reference `failed`, port `partial` on a nonsense query | 1 | `u01`, the Wikipedia prefix-match inversion already on record |

The second group is worth naming precisely because it is the one that is *ours*: when the
off-query guard empties an engine's set, the pool reason should be `off_query`, and in
some outcomes it is recorded as a plain engine failure instead. That is a small, bounded
fix in `assemble` and it is the next change's first task, not this one's — mixing it in
here would make the routing measurement unreadable.

## Risks

| risk | mitigation |
|---|---|
| a vertical's engines are all blocked from this egress, so the pool looks broken | each engine reports its own failure; `parity live` compares name sets, not counts |
| the classifier routes our own fixtures differently from the reference | `parity live` is the check; `t01`/`m01` are the two rows this change exists to move |
| thirteen new engines multiply the request load an engine sees | they are only dispatched for their vertical, and the ledger's rest applies per engine name |
| an engine's JSON shape changes upstream | the parse tests use recorded shapes and would keep passing; the live run is the guard, and it is documented as such |
