# Spec Delta

## Purpose

Serve a cloned mirror or a packed ZIM archive to a local browser, so the site can be read offline with
its relative links and assets resolving as they did when it was cloned.

## ADDED Requirements

### Requirement: Open accepts a mirror directory or a ZIM archive

`ferret open` SHALL accept either a directory containing a mirror or a `.zim` file. It SHALL choose
the archive reader or the static file server from the path, and SHALL fail with a named error when
the path is neither.

#### Scenario: A directory is served as files

- **WHEN** `ferret open ~/.ferret/mirrors/example.com` runs
- **THEN** files under that directory are served over HTTP

#### Scenario: A ZIM is served through the archive reader

- **WHEN** `ferret open example.com.zim` runs
- **THEN** entries are read from the archive, not from a directory

#### Scenario: A missing path is refused

- **WHEN** the path does not exist
- **THEN** the command exits non-zero naming the path
- **AND** no server is started

### Requirement: An archive's root resolves to its main page

For a ZIM, a request for `/` SHALL redirect to the main page's content path when the main page is a
content entry, so relative asset URLs in the saved HTML resolve correctly. A request for a content
path SHALL return that entry's bytes with its recorded MIME type. A miss SHALL be a 404.

#### Scenario: The root redirects to the main page

- **WHEN** a browser requests `/` and the archive's main page is `C/docs/start.html`
- **THEN** the response is a redirect to `/docs/start.html`

#### Scenario: An asset is served with its type

- **WHEN** a page requests `/img/logo.png`
- **THEN** the archive's `C/img/logo.png` bytes are returned
- **AND** `Content-Type` is the entry's recorded type

#### Scenario: An unknown path is a 404

- **WHEN** a path has no matching content entry
- **THEN** the response status is 404

### Requirement: A mirror is served without escaping its root

For a directory, `ferret open` SHALL serve files under that root, resolving a directory request to
its `index.html` where one exists. It SHALL NOT serve a path that escapes the root, and it SHALL NOT
serve the reserved crawl state.

#### Scenario: A directory index is served

- **WHEN** a request names a directory containing `index.html`
- **THEN** that file is returned

#### Scenario: Path traversal is refused

- **WHEN** a request path contains `..` above the mirror root
- **THEN** the response is a 404 or 403
- **AND** no file outside the root is read

#### Scenario: Crawl state stays private

- **WHEN** a request names the reserved state file
- **THEN** the response is a 404

### Requirement: Open binds loopback and says where it listens

The server SHALL bind loopback by default, SHALL print the served URL to stderr, and SHALL open the
system browser unless `--no-open` is given. It SHALL stop on Ctrl-C. A non-loopback bind SHALL require
an explicit host argument.

#### Scenario: The URL is on stderr, not stdout

- **WHEN** `ferret open example.com.zim` starts
- **THEN** the listening URL is written to stderr
- **AND** stdout carries no server output

#### Scenario: No browser is launched on request

- **WHEN** `--no-open` is given
- **THEN** the server starts and prints its URL
- **AND** the browser is not launched

### Requirement: Open is not the REST daemon

`ferret open` SHALL serve only offline content. It SHALL NOT expose the `/v1/` tool routes or the
OpenAPI document, and `ferret serve` SHALL keep its current meaning as the REST daemon.

#### Scenario: The tool routes are absent

- **WHEN** a request is made to `/v1/search` on the `open` server
- **THEN** the response is a 404

#### Scenario: Serve still means REST

- **WHEN** `ferret serve` runs
- **THEN** it serves the tool routes as before
- **AND** its behaviour is unchanged by this feature
