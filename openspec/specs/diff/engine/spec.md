# diff/engine Specification

## Purpose
What changed between two texts, in a form a reader can apply: a patch-shaped unified diff with grouped hunks, the changed runs described, and a summary that counts both sides of every change.

## Requirements

### Requirement: Two identical texts carry no diff

When the two sides are equal, the response SHALL report `changed: false` with an
all-zero summary, and SHALL NOT carry a `unified_diff` or `hunks` key.

#### Scenario: an identical pair
- **WHEN** both sides hold the same text
- **THEN** `changed` is false
- **AND** every summary count is 0
- **AND** no diff document is present

### Requirement: A unified diff is patch-shaped

The unified form SHALL begin with `--- old` and `+++ new`, SHALL emit one `@@ -a,b +c,d @@`
header per group of changes, and SHALL use two lines of context, splitting a group when more
than four unchanged lines separate two changes.

#### Scenario: a modified line is one removal and one addition
- **WHEN** one line changes
- **THEN** the diff carries the old line with `-` and the new line with `+`
- **AND** its header counts one line on each side

#### Scenario: distant changes are separate groups
- **WHEN** two changes are separated by more than four unchanged lines
- **THEN** each gets its own `@@` header

### Requirement: Adjacent removals and additions pair into modifications

The summary SHALL count a run of removals next to a run of additions as `modified_lines` up
to the smaller of the two runs, and count only the remainder as added or removed.

#### Scenario: one line replaced
- **WHEN** one line is replaced by one other line
- **THEN** `modified_lines` is 1
- **AND** `added_lines` and `removed_lines` are 0

#### Scenario: a removal with nothing to pair
- **WHEN** a line is removed and no line is added beside it
- **THEN** `removed_lines` is 1 and `modified_lines` is 0

### Requirement: Character cost counts both sides of every change

`total_changed_chars` SHALL sum the length of every removed line and every added line as the
edit script emitted them, so a replaced line costs its old length plus its new length.

#### Scenario: a single removal
- **WHEN** a nine-character line is removed and nothing is added
- **THEN** `total_changed_chars` is 9

### Requirement: Hunks describe the changed runs

The hunk form SHALL report each run of changes as a `before`/`after` pair with a
`change_type` of `added`, `removed` or `modified`.

#### Scenario: an added run has an empty before
- **WHEN** text is only added
- **THEN** the hunk's `before` is empty and its type is `added`

#### Scenario: word granularity emits token-level hunks
- **WHEN** the caller asks for word granularity
- **THEN** a hunk carries only the changed words, not the whole line
- **AND** the unified diff remains line-shaped, which is the reference's behaviour

### Requirement: Granularity selects how hunks are computed, not how the diff is rendered

A request for word granularity SHALL change the hunks and the character count, and SHALL NOT
change the unified diff's line-level shape.

#### Scenario: word granularity leaves the unified diff alone
- **WHEN** a one-line text changes by three words and word granularity is requested
- **THEN** the unified diff shows the whole line removed and re-added

### Requirement: An unimplemented granularity names itself

A granularity this build does not implement SHALL return a notice naming it and the
granularities that work, and SHALL NOT return another granularity's output under the
requested name.

#### Scenario: asking for a section diff
- **WHEN** a caller asks for section granularity
- **THEN** the response carries a notice naming it as unimplemented
- **AND** names line and word as available
