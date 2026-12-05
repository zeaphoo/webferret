# research/pipeline Specification

## Purpose
Answering a question from the web without a language model: decompose it, fan out, decide what counts as a source, and return a brief whose every citation resolves — saying plainly that the report is evidence, not synthesis.

## Requirements

### Requirement: A question is decomposed into sub-queries, verbatim first

A research call SHALL break its question into the depth's number of sub-queries using the
comparison, how-to, concept or general template, SHALL prepend the original question verbatim when
the templates did not produce it, and SHALL classify the question's type.

#### Scenario: the original survives the template
- **WHEN** a comparison question naming a specific term is decomposed
- **THEN** the original phrasing is the first sub-query
- **AND** it appears only once, matched case-insensitively

#### Scenario: a depth fixes the count
- **WHEN** the depth is `quick`
- **THEN** two planned sub-queries are produced, plus the original

### Requirement: Candidates are merged on URL and scored by engine agreement

Raw results SHALL be merged on the normalised URL keeping the highest score, SHALL accumulate the
engines that returned each page, and SHALL be re-ranked by consensus, authority and recency boosts
before any gate runs.

#### Scenario: two engines agree
- **WHEN** the same page is returned by two engines
- **THEN** it carries both engine names and scores above the same page from one engine

#### Scenario: the canonical domain wins
- **WHEN** the question names a subject whose canonical domain is known and a page comes from it
- **THEN** that page outranks an otherwise equal page from an unrelated host

### Requirement: Three gates, each reporting what it dropped

A candidate SHALL be rejected for URL shape (homepage, search results page, LinkedIn promo), for a
negative score outside the breadth-keep window, or for content that is both thin and off-topic, and
every rejection SHALL be reported with a reason and the stage that made it.

#### Scenario: a homepage
- **WHEN** a candidate is a bare root with no query
- **THEN** it is rejected as `homepage` at stage `url-shape`

#### Scenario: a shell capture
- **WHEN** the fetch reports a `shell` completeness level
- **THEN** the page is rejected as `shell-content` and never becomes a source

#### Scenario: the gate fails open
- **WHEN** every fetched page would be gated away
- **THEN** the fetched pages are returned anyway

### Requirement: A brief is built, and every index in it resolves

The response SHALL carry a brief with topics, one quoted highlight per source, key findings with
their source indices, cross-references two or more sources share, the gaps the sources leave, and —
for a comparison question — the sentences that compare. Every source index SHALL be 0-based into
the output `sources` array.

#### Scenario: an unfetched row does not shift a citation
- **WHEN** a source with no body precedes a source with one
- **THEN** the finding's index points at the fetched source, not at its position in the fetched view

#### Scenario: a gap names itself
- **WHEN** a sub-query's significant words are scarce in the sources
- **THEN** the brief reports `Limited coverage for: "<sub-query>"`

### Requirement: The report is rendered from the brief, with its citations

The report SHALL be a markdown document whose `[n]` markers index `sources` from one, that quotes
sources rather than asserting, and that says when its summary is heuristic.

#### Scenario: a quoted verdict
- **WHEN** a comparison produced tradeoffs
- **THEN** the verdict is those sentences, each cited

#### Scenario: no tradeoffs
- **WHEN** no tradeoff was found
- **THEN** the verdict is labelled `Summary (heuristic)` and cites the top findings per claim

#### Scenario: an injected heading cannot survive
- **WHEN** a source's text begins with a markdown heading or contains a citation-shaped token
- **THEN** the heading is neutralised and the token is defused

### Requirement: Input is validated and refused by name

A call SHALL refuse an empty question, an unknown depth naming the three that exist, and a
`max_sources` outside 1..50, each with a reason and the stage `research`.

#### Scenario: an unknown depth
- **WHEN** a caller asks for depth `deep`
- **THEN** the error names quick, standard and comprehensive

### Requirement: No model is claimed

The response SHALL report `sampling_supported: false` and SHALL NOT claim a synthesised report.

#### Scenario: every call
- **WHEN** any research call succeeds
- **THEN** `sampling_supported` is false and the report is a brief
