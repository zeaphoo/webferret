# Spec Delta

## Purpose

Collapse a cloned mirror into one portable ZIM archive: a compressed, indexed, read-only file that a
local reader or any ZIM reader can browse without unpacking.

## ADDED Requirements

### Requirement: A pack turns every mirror file into a content entry

A pack SHALL walk the mirror directory and add every regular file as a `C/` entry whose URL is its
forward-slash path relative to the mirror root. The entry's MIME type SHALL be derived from its
extension, falling back to a generic binary type. The reserved state file SHALL be excluded.

#### Scenario: HTML and images become content entries

- **WHEN** a mirror contains `index.html` and `_ferret/assets/example.com/logo.png`
- **THEN** the archive contains `C/index.html` and `C/_ferret/assets/example.com/logo.png`
- **AND** their MIME types are `text/html` and `image/png`

#### Scenario: Resume state is not published

- **WHEN** the mirror has a state file under the reserved directory
- **THEN** that file is absent from the archive

### Requirement: A pack is deterministic

Packing the same mirror twice SHALL produce byte-identical archives. The archive UUID SHALL be derived
from the entries' keys and contents, not from a clock or a random source.

#### Scenario: Two packs of one mirror are identical

- **WHEN** the same mirror is packed twice with the same options
- **THEN** the two files have the same bytes and the same UUID

#### Scenario: A changed page changes the UUID

- **WHEN** one page's bytes change between two packs
- **THEN** the archive UUID changes

### Requirement: An archive names its entry point and metadata

A pack SHALL choose a main page, record it in the header, and add a `W/mainPage` redirect to it. It
SHALL write the mandatory metadata: at least `Title`, `Language`, `Description`, `Creator`, `Date`
and `Source`. When the mirror has HTML but no root `index.html`, it SHALL synthesise a script-free
index page linking the HTML pages and use that as the main page.

#### Scenario: The root index is the main page

- **WHEN** the mirror contains `index.html`
- **THEN** the archive's main page is that entry
- **AND** `W/mainPage` redirects to it

#### Scenario: A mirror without a root index gets one

- **WHEN** the mirror contains several HTML pages and no `index.html`
- **THEN** a generated `index.html` links the pages
- **AND** it becomes the main page

#### Scenario: A page title is the entry title

- **WHEN** an HTML page has a `<title>`
- **THEN** the archive entry's title is that text, not its URL path

### Requirement: Archive layout follows the ZIM format

A packed archive SHALL be a valid ZIM file: the format magic and version, the MIME list, URL, title
and cluster pointer lists, URL-ordered directory entries, clusters, an absolute checksum position,
and a trailing MD5 over all preceding bytes. Every redirect target SHALL resolve to an existing
entry.

#### Scenario: The archive reads back through the mirror's own reader

- **WHEN** a packed archive is opened for reading
- **THEN** every content entry written can be looked up by its URL
- **AND** its bytes and MIME type are unchanged

#### Scenario: A dangling redirect is refused

- **WHEN** a redirect is added for a target that has no entry
- **THEN** packing fails with an error naming both keys
- **AND** no partial archive is left in place

### Requirement: Compression depends on the entry type

Text entries SHALL be grouped into zstd-compressed clusters and binary entries SHALL be stored
uncompressed. `--no-compress` SHALL store every cluster raw. A reader SHALL be able to open both
forms.

#### Scenario: Text compresses and media does not

- **WHEN** a mirror with an HTML page and a PNG is packed
- **THEN** the HTML's cluster is marked zstd
- **AND** the PNG's cluster is stored

#### Scenario: No-compress is still readable

- **WHEN** a mirror is packed with `--no-compress`
- **THEN** every cluster is stored raw
- **AND** the archive reads back correctly

### Requirement: Pack resolves its inputs and refuses bad ones

A bare host name SHALL resolve against the configured mirror root. With no `--out`, the output SHALL
be `<mirror-base-name>.zim`. A path that is not a directory, an unreadable file, or an output that
cannot be written SHALL produce a non-zero exit and a named error. The archive SHALL be written to a
temporary file and renamed only after a successful pack.

#### Scenario: A bare host finds its mirror

- **WHEN** `ferret pack example.com` runs and `<mirror-root>/example.com` exists
- **THEN** that directory is packed
- **AND** the default output is `example.com.zim`

#### Scenario: A failed pack leaves no half-written archive

- **WHEN** writing the archive fails
- **THEN** the destination path is not left containing a truncated file
