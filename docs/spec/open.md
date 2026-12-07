# `open`

Serve a mirror directory or a packed ZIM archive to a local browser. `open` is a viewer; `serve` is
the REST daemon, and the two names must not be confused.

## What is accepted

| input | handler |
|---|---|
| a directory | static files under that root |
| a file ending `.zim` (case-insensitive) | the archive reader |
| a packed `ferret` binary | the embedded archive, checked before argument parsing |
| a file with another extension | `Neither` error before a socket is bound |
| a missing path | `Missing` error before a socket is bound |

## Archive handler

- `/` looks up the main page. If it is a `C/` entry, the response is `302 Location: /<main-url>`. The
  redirect is required, not cosmetic: a saved page's relative asset URLs were computed for its own
  nested path, and serving its bytes at `/` resolves them against the wrong base.
- `/a/b.png` is a direct `C/a/b.png` lookup. The bytes and the entry's recorded MIME type are
  returned.
- A miss is `404`. A corrupt archive is `500` with a prose body.
- The query string and fragment are ignored. The path is percent-decoded exactly once.

There is no directory listing, range support, or on-the-fly compression.

## Directory handler

- The path is percent-decoded once, the query/fragment is dropped, and a `..` component is refused
  before the filesystem sees it.
- Both the root and the target are canonicalised; a target outside the root (including a symlink that
  points outside) is `404`.
- A directory resolves to its `index.html`; a missing index is `404`.
- The reserved crawl state (`<reserved>/state.json` and its temp) is `404`. Assets under the reserved
  directory are served normally. `--reserved` should match the name the clone used when it is not
  `_ferret`.
- A permission error is `403`; any other read error is `500`.

## Search

When the archive carries the private index (`ferret pack --index`), `/search?q=<terms>` returns JSON:

```json
{"query":"mini","results":[{"path":"index.html","title":"Mini mirror","score":1.25}]}
```

`limit` is optional (default 20, maximum 50). A missing query is `400`; an archive without an index is
`404` with a sentence naming `--index`. This is the private Tantivy index, not Kiwix's Xapian
in-reader search; a directory target has no search route.

## Embedded archive

A binary produced by `ferret pack --format binary` carries a ZIM after the executable and a
`FERROFF1` trailer. `ferret` checks that trailer first; when it is present, the command line is
ignored and `open_embedded` binds loopback, prints the URL, launches a browser and serves the archive
through the same handler. There is no way to run the CLI from a packed binary, which is the point: the
artifact is the site.

## Binding and the browser

- Default `127.0.0.1:0`: loopback and a free port. `--addr` accepts any `host:port`; use
  `--addr 127.0.0.1:8800` when a script expects kage's fixed port.
- The URL is printed to stderr. stdout stays empty.
- A browser is launched with `open` (macOS), `xdg-open` (Linux), or `cmd /C start` (Windows), unless
  `--no-open`. A failed launch is a warning; the server keeps running.
- Ctrl-C stops the listener. `--no-open` is the flag for a script or a container.

## Not served

`/v1/*`, `/health`, `/openapi.json`, and every other REST route are `404`s. `ferret serve` keeps its
current meaning: the REST surface over the eight tools.

## Acceptance

| pin | means |
|---|---|
| `/` on an archive with main page `docs/start.html` is a 302 to `/docs/start.html` | nested main page |
| `/docs/start.html` returns the page and its type | content lookup |
| `/_ferret/assets/logo.png` is served | reserved assets are public |
| `/_ferret/state.json` is a 404 | crawl state is private |
| `/../Cargo.toml` is a 404 | traversal |
| `/v1/search` is a 404 on the open server | not the REST daemon |
| the URL appears on stderr, not stdout | the machine channel stays clean |
