# Spec Delta — search/rerank

## Purpose

An optional, install-level reranking service that rescoring the fused list.

## ADDED Requirements

### Requirement: Reranking is off unless configured

With no `FERRET_RERANK_API_BASE`, `search` SHALL NOT make a rerank request and
`evidence_score.components.cross_encoder` SHALL stay absent.

#### Scenario: the keyless install
- **WHEN** no endpoint is configured
- **THEN** the fused order is the answer
- **AND** no network request goes to a rerank service

### Requirement: A configured service rescoring the fused list

When configured, the fused results SHALL be sent as `title`+`snippet` documents to
`POST <base>/rerank` with the configured model and `top_n`, and the answer SHALL reorder them by
score.

#### Scenario: a reordered answer
- **WHEN** the service scores the second candidate highest
- **THEN** that result leads
- **AND** `relevance_score` and `components.cross_encoder` are the service's score
- **AND** `evidence_score.final` remains the fusion composite

### Requirement: A malformed answer is an error, not a partial ranking

A missing `results` array, an out-of-range or duplicate index, a missing or non-finite score, fewer
results than requested, a non-2xx status, invalid JSON or a timeout SHALL discard the service's
answer.

#### Scenario: fusion order kept
- **WHEN** the service replies 500
- **THEN** the results keep their fusion order
- **AND** the response carries a `warning` naming the reranker

### Requirement: The threshold drops low scores before counting

`FERRET_RELEVANCE_THRESHOLD` SHALL drop results whose rerank score is below it, before filters,
telemetry and truncation.

#### Scenario: one candidate below the bar
- **WHEN** the threshold is 0.5 and a candidate scores 0.2
- **THEN** it is absent from `results`
- **AND** `dedup_kept` and `status` describe the remaining answer

### Requirement: The key is never exposed

The API key SHALL be sent only as a bearer header and SHALL NOT appear in logs or `Debug` output.
