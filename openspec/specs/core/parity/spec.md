# core/parity Specification

## Purpose
The three layers parity is judged on (shape, degradation, ranking), what each one is allowed to assert with no clean egress, and the rule that an unmeasurable layer is deferred rather than faked.

## Requirements

### Requirement: Parity is defined as three separable layers

The project MUST NOT use "parity" as one undifferentiated claim. Each layer has
its own evidence and its own status, and a change MUST state which layer it is
accountable for.

The layers are: **shape parity** (offline, mandatory), **degradation parity**
(network, fair under any egress), and **ranking parity** (network, needs a
healthy egress).

#### Scenario: Reporting parity status

- **WHEN** a change claims to have achieved parity
- **THEN** it names the layer
- **AND** it cites the check that produced the evidence

#### Scenario: Shape parity is not satisfied

- **WHEN** any Rust output fails the shape check
- **THEN** the build fails
- **AND** no other layer's result can compensate for it

### Requirement: Shape parity is checked offline against captured output

A check MUST compare Rust-produced output against the captured golden files with
no network access, and MUST fail on any of: a missing required field, a field
present where the capture says it is conditional, a type mismatch, or a value
outside a closed set.

#### Scenario: A required field is missing

- **WHEN** a Rust search response omits `engine_telemetry`
- **THEN** the check fails and names the missing path
- **AND** it names the golden file that proves the field is required

#### Scenario: A conditional field is always present

- **WHEN** a Rust search response includes
  `evidence_score.components.cross_encoder` on a fast-tier result
- **THEN** the check fails, because the capture shows the field absent when the
  reranker did not run
- **AND** the failure names both the path and the tier that exposes it

#### Scenario: A value outside a closed set

- **WHEN** a Rust response reports a `status` value not present in the captured
  closed set
- **THEN** the check fails and lists the permitted values

#### Scenario: The check runs without a network

- **WHEN** the shape check runs with no network access and no browser installed
- **THEN** it still completes and reports a pass or fail
- **AND** it does not attempt to reach any engine or origin

### Requirement: The contract is derived, never hand-maintained

The field inventory and the closed value sets MUST be generated from captured
output. A hand-edited contract file is a defect even when it is correct, because
it can no longer be regenerated.

#### Scenario: Adding a field to the contract

- **WHEN** a new field needs to appear in the contract
- **THEN** it is added by extending the fixture set or the derivation script
- **AND** the golden capture and the contract are regenerated together
- **AND** the regenerated files show up in the change's diff

#### Scenario: A contract file is edited directly

- **WHEN** a contract file differs from what the derivation script produces
- **THEN** the regeneration check fails
- **AND** it reports which file was edited by hand

### Requirement: Captures record their environment and their degradations

A capture MUST record the reference version, the entrypoint used, the arguments
passed, the wall-clock duration, and the process outcome for every run. A capture
MUST also state plainly when the environment degraded it.

#### Scenario: Recording a run

- **WHEN** a fixture is captured
- **THEN** the record contains the reference version, the exact arguments, the
  duration, the exit status, and whether the run timed out
- **AND** it contains the tail of the reference's log for diagnosis

#### Scenario: Capturing under a degraded egress

- **WHEN** more than a fifth of search runs return zero results
- **THEN** the generated report opens with a degradation warning
- **AND** the warning names the cause and states which conclusions the capture
  cannot support

#### Scenario: Choosing a reference build

- **WHEN** several reference installs are present
- **THEN** the highest version wins unless one is named explicitly
- **AND** the choice is recorded so a later capture is comparable

### Requirement: Ranking parity is deferred, not guessed

Until a healthy egress is available, a ranking threshold MUST NOT be set. A
number invented without evidence becomes a target that shapes the implementation
for no reason.

#### Scenario: A change claims ranking parity

- **WHEN** a change asserts a top-N overlap figure
- **THEN** it cites a capture taken under conditions that could produce it
- **AND** a capture recorded under a captcha'd egress does not qualify

#### Scenario: Degradation parity is compared instead

- **WHEN** only a degraded egress is available
- **THEN** both runtimes are run at the same moment against the same fixtures
- **AND** the compared dimensions are status, reason, engine warnings, and
  empty-set behaviour
- **AND** the result is reported as degradation parity, not ranking parity

### Requirement: Divergence from the reference is recorded explicitly

A behavior that intentionally differs from the reference MUST be recorded with
its reason before the change that introduces it is archived. An unrecorded
divergence is a defect.

#### Scenario: Declining to port a reference bug

- **WHEN** the reference has a defect the port does not reproduce
- **THEN** the divergence is recorded with the observed evidence
- **AND** the record states what the port does instead

#### Scenario: Divergence is discovered after the fact

- **WHEN** a parity check shows a difference that was not recorded
- **THEN** the change does not archive until the difference is either fixed or
  recorded
