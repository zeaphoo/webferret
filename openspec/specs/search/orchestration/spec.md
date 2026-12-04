# search/orchestration Specification

## Purpose
How a query becomes a result set: intent, engine selection, the three budgets, and the fusion and scoring rules that decide what survives.

## Requirements

### Requirement: A search always reports why it produced what it produced

Every search response MUST carry `status`, and MUST carry `reason` whenever the
status is not `ok`. A caller MUST be able to distinguish "the web had nothing"
from "our engines were blocked" without parsing prose.

#### Scenario: Results with a failed engine

- **WHEN** at least one result is returned and at least one dispatched engine failed
- **THEN** `status` is `partial` and `reason` is `some_engines_failed`

#### Scenario: Results with no failed engine

- **WHEN** every dispatched engine answered and at least one result is returned
- **THEN** `status` is `ok` and `reason` is absent

#### Scenario: Every engine returned nothing

- **WHEN** every dispatched engine answered successfully and none returned a result
- **THEN** `status` is `empty` and `reason` is `no_results`
- **AND** the response is a success, not an error

#### Scenario: Every engine failed

- **WHEN** no result is returned and every dispatched engine failed
- **THEN** `status` is `failed` and `reason` is `all_engines_failed`

### Requirement: Per-engine telemetry is always present

Every non-cached search response MUST carry one `engine_telemetry` entry per
engine that was dispatched, whether it answered, failed, or was skipped.

#### Scenario: An engine was skipped because it is resting

- **WHEN** an engine is inside its post-failure rest window
- **THEN** its telemetry entry has outcome `skipped`
- **AND** `reason` reports why it is resting
- **AND** `cooldown_remaining_ms` reports the remaining rest when known

#### Scenario: An engine outlived the pool budget

- **WHEN** an engine has not answered by the pool's soft deadline
- **THEN** its telemetry entry is recorded as an error with a timeout explanation
- **AND** the response is not held back waiting for it

#### Scenario: `engines_used` names contributors only

- **WHEN** the telemetry contains an engine that returned nothing
- **THEN** that engine does not appear in `engines_used`
- **AND** every engine that contributed at least one surviving result does

### Requirement: Rank fusion is weighted and explainable

Merged ordering MUST be produced by reciprocal-rank fusion weighted per engine,
and every surviving result MUST carry the components that produced its score.

#### Scenario: A result contributed by two engines outranks a single contribution

- **WHEN** one URL appears in two engines' lists and another appears in one, at
  comparable ranks
- **THEN** the doubly-contributed URL ranks higher

#### Scenario: Every result carries its score decomposition

- **WHEN** a result is returned from a fresh search
- **THEN** it carries `evidence_score.final`
- **AND** `evidence_score.components` containing at least `base_rrf`,
  `domain_quality`, `lexical_alignment` and `engine_consensus`
- **AND** a human-readable `explanation`

#### Scenario: Scores are normalised

- **WHEN** a search returns more than one result
- **THEN** the top result's `evidence_score.final` is `1.0` or less
- **AND** no result's final score exceeds it

### Requirement: Fast tier reaches no page and says so

A fast-tier search MUST NOT fetch page bodies. A caller that needs text must be
told to ask for it rather than silently receiving snippets it believes are
content.

#### Scenario: Fast-tier search returns snippets only

- **WHEN** a search runs at fast depth
- **THEN** no result carries `markdown_content`
- **AND** `fetch_time_ms` is `0`
- **AND** `fetch_method` is absent from the response

#### Scenario: A caller asks for page text at fast depth

- **WHEN** a search is requested with page reading at fast depth
- **THEN** the response is still produced
- **AND** it carries a notice naming the depth that would read pages

### Requirement: Query intent selects the engine pool before dispatch

The engine set MUST be chosen from the classified intent, and the classification
MUST be reported so a caller can see which pool ran.

#### Scenario: Intent is reported

- **WHEN** any search response is produced
- **THEN** `query_understanding.intent` is one of the closed vertical set
- **AND** it names the pool that was actually dispatched

#### Scenario: A caller overrides the classification

- **WHEN** the caller names a vertical explicitly
- **THEN** that vertical's pool is dispatched
- **AND** the reported intent is the caller's, not the classifier's
