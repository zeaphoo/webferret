# Implementation plan — site extractors

1. **The layer first**: outcome type, registry, host matchers. Behaviour that is not a shape —
   which hosts, what declines — belongs in one file so the shapes stay small.
2. **Shapes one at a time**, each with its fixture, in dispatch order.
3. **Wire last**: `extract mode=site` and `fetch.extractor`, because both are reporting surfaces over
   code that already works.
4. **Fixtures, not captures**: these tests pin the rules (host, region, order), and a capture would
   pin somebody else's markup instead.

## Risks

- **A lookalike host matching.** Tested three ways: a `not…` prefix, a `.evil.example` suffix, and an
  Amazon storefront that is a different domain.
- **A block page read as content.** Phrase lists plus the `Blocked` outcome, and the pipeline leaving
  `extractor` absent.
- **An extractor that never fires in the wild.** Each shape is pinned by markup that the site has
  shipped for years; a redesign makes the fixture wrong, and the diff says so.
- **A runaway JSON scan on YouTube.** Both the scan distance and the blob size are capped.
