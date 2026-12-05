# watch/jobs Specification

## Purpose
Watching a URL for changes: an identity two implementations can share, a guard applied before a URL is persisted, a check that treats "the page went away" as the change it is, and no daemon.

## Requirements

### Requirement: A job's identity is a fingerprint of what was asked for

A job SHALL be identified by sha256 over its URL, interval and selector, separated by NUL bytes,
so that the same request twice returns the same row and a directory written by either
implementation holds one row per watched URL.

#### Scenario: the same request twice
- **WHEN** a caller creates the same URL and interval twice
- **THEN** the second call returns the first job, with its original `created_at`

#### Scenario: a different interval
- **WHEN** the same URL is created with a different interval
- **THEN** it is a second job

### Requirement: A single create reports the job twice

A create with one URL SHALL report the job as both `job` and `jobs[0]`, which are the same
object; a batch create SHALL report only `jobs`.

#### Scenario: one URL
- **WHEN** a caller creates one job
- **THEN** `job` and `jobs[0]` have the same id

#### Scenario: two fields at once
- **WHEN** a caller passes both `url` and `urls`
- **THEN** the request is refused, naming both fields

### Requirement: The interval floor is enforced, not clamped

An interval below 60 seconds SHALL be refused with a reason naming the floor.

#### Scenario: five seconds
- **WHEN** a caller asks for a 5 second interval
- **THEN** the response says `interval_seconds must be >= 60`
- **AND** no job is created

### Requirement: A watched URL is guarded before it is persisted

A create SHALL refuse non-http(s) schemes, loopback, unspecified, RFC 1918, link-local and IPv6
private addresses, and SHALL apply the same guard to a webhook URL. The guard SHALL be re-applied
at check time, so a policy that tightens is not grandfathered out.

#### Scenario: loopback
- **WHEN** a caller watches `http://127.0.0.1:8080/admin`
- **THEN** the request is refused and nothing is stored

#### Scenario: a stored job whose URL is no longer allowed
- **WHEN** a check runs against a job whose URL the guard now refuses
- **THEN** the report carries an error and no fetch is made

### Requirement: A check is a baseline the first time and a comparison after

A check SHALL fetch the URL, hash the full body, and compare it with the job's last hash. The
first successful check SHALL record the hash and report no change. A check SHALL record
`last_check_at` even when it fails, so a broken URL is not hammered.

#### Scenario: the first check
- **WHEN** a job that has never been checked is checked
- **THEN** `changed` is false and `current_hash` is present

#### Scenario: an unchanged page
- **WHEN** a checked page is checked again unchanged
- **THEN** `changed` is false and the hash is the same

#### Scenario: a page that answered, badly
- **WHEN** the fetch completes with a non-2xx status
- **THEN** the body is hashed and the check counts as run, because a page that went away is what a watch most needs to report

### Requirement: Staleness is computed when read

`staleness_seconds` SHALL be derived from `last_check_at` (or `created_at` when never checked)
at read time: positive when overdue, negative when not yet due.

#### Scenario: a fresh job
- **WHEN** a job is created
- **THEN** its staleness is negative, because it is not due yet

### Requirement: Execution is lazy and says so

There SHALL be no background daemon. An overdue job SHALL be checked when another tool call
sweeps, or when a caller asks for a check explicitly, and every mutating reply SHALL carry a
notice saying that jobs run only while a long-lived session is active.

#### Scenario: a mutation
- **WHEN** a caller creates, pauses, resumes or deletes a job
- **THEN** the reply carries a `notice` naming the condition under which jobs run

#### Scenario: an overdue job
- **WHEN** a job's interval has elapsed and another tool is called
- **THEN** the job is checked without delaying that tool's answer

### Requirement: A webhook redirect is not followed

A webhook delivery SHALL refuse to follow a redirect, because the target of one may be an address
the guard already refused.

#### Scenario: a 307
- **WHEN** the webhook answers with a redirect
- **THEN** the delivery is reported as failed and no further request is made
