# Spec Delta — fetch/site-extractors

## Purpose

Pages that are not articles, read in the shape their site is known for.

## ADDED Requirements

### Requirement: A site shape replaces the body pass

The reader SHALL try the site extractors before the generic readability pass. A hit SHALL replace the
title, the markdown, and the region links and images are collected from; metadata SHALL still come
from the document.

#### Scenario: a GitHub issue
- **WHEN** `https://github.com/o/r/issues/42` is fetched
- **THEN** the markdown starts with the issue title, carries its state and labels
- **AND** `extractor` is `site:github`

#### Scenario: an unknown page
- **WHEN** a page on a host no extractor knows is fetched
- **THEN** the markdown comes from the generic pass
- **AND** `extractor` is absent

### Requirement: Host, path and markup must agree

An extractor SHALL match only when its host rule (exact, exact-or-subdomain, or explicit list), its
path rule and its markup rule all agree. Lookalike hosts SHALL NOT match.

#### Scenario: a lookalike host
- **WHEN** `https://github.com.evil.example/o/r/issues/42` is read
- **THEN** no site extractor matches

#### Scenario: a known host, wrong page
- **WHEN** `https://github.com/o/r/tree/main` is read
- **THEN** the GitHub extractor declines

### Requirement: A block page is reported, not summarised

A known site whose body is a challenge or robot-check page SHALL produce a block outcome, not a hit.

#### Scenario: a Reddit block page
- **WHEN** a Reddit URL returns a body containing `blocked by network security`
- **THEN** no site shape is produced
- **AND** `mode=site` answers an error naming the site

### Requirement: `extract mode=site`

`mode=site` SHALL answer `data = {extractor, title, record}` on a hit, an empty object with an error
naming the known sites on a miss, and an empty object with the block reason on a block.

#### Scenario: a Stack Exchange question
- **WHEN** `extract` with `mode: site` reads a question
- **THEN** `data.record.answers` starts with the accepted answer
- **AND** `data.extractor` is `stackexchange`

### Requirement: No extra requests

A site extractor SHALL NOT make a network request. A truncated GitHub blob SHALL report
`truncated: true`; a YouTube record SHALL list caption tracks and return an empty `transcript`.

#### Scenario: a truncated blob
- **WHEN** the embedded payload says the blob is truncated
- **THEN** the record carries `truncated: true` and no raw-file fetch is made
