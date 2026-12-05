# Design

## D1 — The third rung is not a stub, and it says which rung it is

The reference's output type carries `sampling_supported: boolean`, and its fallback result opens with
`## Results: <prompt>`, then `Gathered from N source(s):`, then one block per source. That is not a
degenerate case to be papered over — it is a designed answer for a client with no sampling, and it is
what an unconfigured reference install produces.

So: `sampling_supported` is always `false` here, and the fallback text is the reference's own, down
to the `...` that marks a cut body and the 1 500/6 000 character constants. A caller can tell prose
composed by a model from prose assembled by a program, which is the one distinction an agent without
a model must not blur. The alternative — generating plausible-sounding paragraphs from source text —
would produce a response that is worse than no response, because it would be trusted.

## D2 — `schema` is refused through the reference's own channel

The reference has a path for "schema asked for, cannot be honoured": it sets `warning` and returns
free text rather than emitting a typed object that does not match the ask. Its comment records why
(a wrong-shape grid scored 3.0 where prose scored 6.5).

This build cannot honour a schema at all — the shared grid matcher behind `extract --mode schema` is
not ported, and that mode already says so. So a request carrying one gets the same shape: free text
plus a `warning` naming the gap and pointing at the unimplemented mode. Refusing the whole call would
be defensible, but it would lose the gathering the caller asked for as well, and the reference
already decided that the answer to an unhonourable schema is prose with a warning.

## D3 — Two alignment measures, named after their jobs

`agent/rank.ts` multiplies each result's score by `domainQualityScore(url, vertical, prompt)` and
`(0.5 + 0.5 * lexicalAlignment(prompt, title, snippet))`. Both are ports, verbatim, registries
included: `next.co.uk`, `amazon.com`, `stars.com`, `lists.app`, MDN's `/Web/HTML/Element/` drift on
a database query, dictionary hosts on an error token, and a commercial-TLD penalty.

This port already had `ferret_search::score::{domain_quality, lexical_alignment}` — approximations
written before the reference's versions were read, used by the off-query guard whose threshold
produced the recorded `13/19` degradation figure.

Three options were considered and the third was taken:

1. **Substitute** the reference's functions for the approximations. Rejected: it would move a number
   this project has recorded, with no evidence that it should move, and the off-query guard is a
   different question from brand-collision damping.
2. **Merge** them into one function with a flag. Rejected: two thresholds would end up in one body
   and neither reader could say which one fired.
3. **Keep both, name both after their job.** `score::lexical_alignment` is the off-query guard;
   `agent::rank::lexical_alignment` is the reference's brand-collision measure. Two functions with
   near-identical names is a smell, so the doc comment on the agent's version says which is which,
   why they differ, and that the coexistence is a recorded inconsistency rather than an oversight.

## D4 — The captures pin the configuration they were taken in

The reference's default `reranker` is `onnx`, and the first capture batch ran with it: 26 s per run,
an 86 MB model download inside the request, and a post-fetch relevance filter quietly removing
sources. That is a configuration this build cannot represent.

The fixtures now carry `env: { "WIGOLO_RERANKER": "none" }`, which `capture.mjs` merges into the
spawn environment and records in each capture's `meta`. A fixture that depends on a reference feature
this port lacks names the setting that turns it off, in the fixture, where it can be read — not in an
operator's shell history.

## D5 — The post-fetch filter does not run, and that is the reference's own rule

`executor.ts` only scores and filters fetched sources when `reranker !== 'none'`, with the comment
that the token-overlap fallback "is too noisy to drop sources from on its own". `reranker` is `none`
here, so the filter is skipped — the same condition the captures were taken under, and every fetched
page survives.

## D6 — A requested name that cannot be honoured is refused, not substituted

`citation_format` accepts `numbered`, `anthropic_tags` and `json` in the reference. Only `numbered`
is implemented here (which is what the reference does by default), so the other two are **refused by
name**: rendering numbered citations under `anthropic_tags` would misreport which style the caller
received, and a caller parsing `<source id="...">` tags would get prose.

`stream` is different: it is accepted and ignored, because it asks for progress notifications the
result does not depend on. Ignoring it changes nothing a caller reads; substituting a citation style
changes everything a caller parses. The tool description says both.

## D7 — `evidence[].score` is a float, and the capture could not say so

Seven captures, every one of them through the keyless path, where the score is the source's
`relevance_score` of `1.0`. `JSON.stringify(1.0)` is `1`. So the contract typed the field `integer`
on seven instances of `1`, and the generated Rust field would have been `i64`.

The reference declares `score: number` and its reranked path emits `7.762514114379883`. A float field
typed integer is a wire mismatch waiting for the first non-integral score, so `EXACT_TYPES` corrects
it to `f64` with the reason attached, and `COMMENT_OVERRIDES` puts that reason in the generated file.
This is the one place in the change where a measured type is deliberately overridden — recorded
rather than quietly patched.

## D8 — A sample is evidence for the type beside it

`derive-contract.mjs` unioned samples **across tools** before writing a per-tool table. So
`agent`'s `warning` row was shown with `search`'s sample, `all engines failed or no results`. That
is not a cosmetic bug: the sample column exists to justify the type next to it, and evidence from a
different tool is not evidence.

Samples are now recorded per tool (`samples_by_tool`), with the union kept for compatibility. Found
because this change was reading the `agent` table to check a type.

## D9 — Shared code lives where the reference shares it

`highlights`, `evidence` and `dedup` were inside `ferret-research` because research was the first
tool that needed them. The reference keeps all three in `src/search/` and calls them from search,
research and agent.

They moved to `ferret-search` (`highlights.rs`, `evidence.rs`, `dedup.rs`) with their tests, and
`ferret-research` re-exports them, so no call site changed and there is one implementation of each.
Two consequences worth naming:

* `evidence::EvidenceItem::to_json` is now the one projection, used by research's MCP reply and the
  agent's. A citation id that renders differently in two tools is a citation id nobody can
  cross-check.
* The usefulness filter (`≥ 40 chars`, `≤ 50%` link markup) came with `evidence.ts` and now applies
  to research's evidence too, which is a correction toward the reference rather than a change of
  mind.

## D10 — `FERRET_FETCH_ALLOW_PRIVATE` became real

The SSRF refusal hint has told callers to set `FERRET_FETCH_ALLOW_PRIVATE=1` since `m6a-watch`.
Nothing read it. `agent` is the first caller that passes the policy through (`guard_fetch_url(url,
"url", config.fetch_allow_private)`), so the knob was added to `Config` with a test that it defaults
off and rejects nonsense. A hint that names a variable nobody reads is a promise the program does not
keep.

## D11 — Limits are refusals, not clamps

`max_pages > 100` and `max_time_ms > 600000` are refused with the reference's own sentences
(`max_pages must be at most 100`), asserted against the capture. Clamping would answer a caller who
asked for 500 pages with 3 and no way to know.

## Risks

| risk | mitigation |
|---|---|
| the fallback listing is mistaken for a synthesis | the response says `sampling_supported: false`; the heading is the reference's `## Results:`; the README says it twice |
| two `lexical_alignment` functions drift | each has its own tests and a doc comment naming the other; only the agent's is under the agent's parity suite |
| a future `schema` port forgets the refusal | the refusal is asserted in `validate()`'s tests and named in the tool description |
| the captures' keyless scores typed the wire wrong again | `EXACT_TYPES` + `COMMENT_OVERRIDES` both carry the reason, and `agent_parity.rs` asserts the sampled values |
