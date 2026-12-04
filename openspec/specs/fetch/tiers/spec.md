# fetch/tiers Specification

## Purpose
The escalation ladder for retrieving a page, when a rung may be entered, how a machine failure is distinguished from a page failure, and why a rung that is declared but unbuilt must refuse instead of degrading silently.

## Requirements

### Requirement: A fetch names the tier that served it

Every successful fetch MUST report which rung of the ladder produced the bytes,
so a caller can reason about freshness, completeness and cost.

#### Scenario: Served by the plain HTTP tier

- **WHEN** a page is retrieved with a single HTTP request and no escalation
- **THEN** `fetch_method` is `http`

#### Scenario: No tier could serve the page

- **WHEN** no rung of the ladder can retrieve the page
- **THEN** the failure carries a machine code and a stage
- **AND** no partial or challenge body is returned as content

### Requirement: An unavailable tier is a machine failure, not a page failure

When the ladder cannot continue because a component is missing from the host, the
response MUST say so with a machine-failure code and MUST NOT describe the target
page as broken. This is divergence D-2: the reference installs the component
inside the request, which this port does not do.

#### Scenario: The page needs rendering and no browser is installed

- **WHEN** the HTTP rung returns a shell that requires JavaScript
- **THEN** the failure code is the browser-unavailable machine code
- **AND** the hint names the command that installs the engine
- **AND** the response does not claim the page returned an error status

#### Scenario: A machine failure is not cached as a settled read

- **WHEN** a fetch fails with a machine-failure code
- **THEN** the failure is not recorded as a finished read of that page
- **AND** a later attempt after installing the component retries the page

### Requirement: Response bodies are read under a byte cap

A fetch MUST bound how much it reads, and MUST report truncation rather than
silently returning a prefix.

#### Scenario: A body exceeds the cap

- **WHEN** a response body is larger than the configured maximum
- **THEN** reading stops at the cap
- **AND** the failure or the truncation is reported to the caller

#### Scenario: The cap is not reached

- **WHEN** a body fits within the cap
- **THEN** it is read whole and no truncation is reported

### Requirement: Escalation is driven by observed signals, not by hostname guesses

The ladder MUST escalate only in response to something it observed about the
response — an anti-bot status, a challenge body, an unrendered shell — or to an
explicit caller request. A bare list of "sites that usually need a browser" is not
a substitute for a signal.

#### Scenario: A challenge status is observed

- **WHEN** the HTTP rung receives an anti-bot status or a recognised challenge body
- **THEN** the ladder escalates rather than returning the challenge as content
- **AND** when no higher rung can serve it, the failure is the blocked-by-challenge
  page failure

#### Scenario: A caller forces rendering

- **WHEN** the caller requests rendering explicitly
- **THEN** the ladder skips the plain HTTP rung
- **AND** if no browser tier exists, the machine-failure code is returned

#### Scenario: An ordinary page is served without escalation

- **WHEN** the HTTP rung returns a body that is neither a challenge nor a shell
- **THEN** no higher rung is attempted
- **AND** the response reports the HTTP tier

### Requirement: Extraction produces markdown, metadata and links together

A successful fetch MUST return the page as markdown, plus the metadata it could
extract and the links it found, from one parse of one body.

#### Scenario: A readable article

- **WHEN** the body contains an article
- **THEN** `markdown` contains its prose
- **AND** navigation and boilerplate are not the dominant content
- **AND** `title` is non-empty

#### Scenario: A page with no extractable text

- **WHEN** the body is retrieved but no prose can be extracted
- **THEN** `markdown` is empty rather than filled with chrome
- **AND** the response still succeeds, because the page itself was readable

#### Scenario: Relative links are resolved

- **WHEN** the page contains relative links or image sources
- **THEN** every returned link and image is an absolute URL

### Requirement: The browser is managed, never discovered

A browser build MUST come from one of exactly two places: a build this project
installed, or a path the user named explicitly. The system's own browser MUST NOT
be probed.

The reference does not probe, and this port reproduced why: a host browser of an
unexpected revision looks installed, so the tier reports itself ready, and the
failure surfaces either as an unexplained launch error or as an auto-install
attempt inside a request.

#### Scenario: No browser installed

- **WHEN** a fetch needs rendering and no managed build exists and
  `FERRET_BROWSER_PATH` is unset
- **THEN** the failure code is the browser-unavailable machine code
- **AND** the hint names the install command
- **AND** nothing is downloaded during the request

#### Scenario: A host browser exists but is not named

- **WHEN** Chrome is installed system-wide and nothing points at it
- **THEN** it is not used
- **AND** the response is the same as having no browser at all

#### Scenario: An explicit path is set

- **WHEN** `FERRET_BROWSER_PATH` points at an executable file
- **THEN** that binary is used
- **AND** it is never expanded into a search of the system directories

### Requirement: Installation is explicit and atomic

Downloading a browser MUST happen only from an explicit install command, and a
partially written archive or half-extracted tree MUST never be observable as an
installed build.

#### Scenario: Installing

- **WHEN** the install command runs
- **THEN** the archive is downloaded to a temporary path, extracted to a staging
  directory, and only then renamed into place
- **AND** the extracted executable is marked executable

#### Scenario: Reinstalling an existing version

- **WHEN** the requested version is already installed
- **THEN** nothing is downloaded
- **AND** the result reports that the build was reused

#### Scenario: A crafted archive

- **WHEN** an archive entry resolves outside the destination directory
- **THEN** extraction fails
- **AND** no file is written outside the staging directory

### Requirement: Rendering waits for content, not for a duration

The time spent waiting for a rendered page MUST be bounded by a ceiling rather
than fixed at a duration, and a page that has stopped changing MUST be read before
that ceiling.

Measured against a real search page: 1.2 s of fixed sleep returned only navigation
chrome, while the results needed closer to 6 s. A fixed constant therefore has to
be the worst case for every page, which makes every fast page slow.

#### Scenario: A static page

- **WHEN** the document text stops growing shortly after navigation
- **THEN** the read happens close to that point, well before the ceiling

#### Scenario: A page that renders slowly

- **WHEN** the document keeps growing until the ceiling is reached
- **THEN** the ceiling is respected
- **AND** the content read includes what rendered in that window

#### Scenario: A page that never renders

- **WHEN** the document remains empty for the whole window
- **THEN** the fetch still succeeds with empty markdown
- **AND** the thinness is reported on the payload, so the caller is not told a shell
  is content

### Requirement: A browser launch reports its own identity

The session MUST record the user agent the browser reports about itself, and that
value MUST be available for diagnostics.

It is recorded rather than enforced: overriding the user agent was measured to make
no difference to a site that had been serving unrelated results, so an override is
not a default. It remains a fact worth logging, because a `HeadlessChrome` token is
still a giveaway on stricter sites.

#### Scenario: Launching

- **WHEN** a browser session starts
- **THEN** it navigates a blank page and reads `navigator.userAgent` over CDP
- **AND** the value is logged with the build description
