# `pack`

Turn a cloned mirror into one ZIM archive. The format is in `ferret-zim`; this module owns the walk,
the MIME types, the main page and the metadata.

## Input and output

`ferret pack <mirror|host>` accepts:

- an existing directory;
- a bare name that exists under `mirror_dir` (`$FERRET_DATA_DIR/mirrors` by default).

The output is `--out`, or `<mirror-directory-name>.zim` in the current directory. A path that exists
but is not a directory is `NotADirectory`; a bare name with no matching directory is `Missing`.

## What becomes an entry

Every regular file under the mirror becomes a `C/<relative-path>` entry. Directories and symlinks are
skipped. The reserved directory's `state.json` and `state.json.tmp` are skipped; assets under the
reserved directory are published, because a saved page links to them.

The MIME type comes from the extension. The table covers the web types a mirror produces (HTML, CSS,
JS, JSON, XML, SVG, images, fonts, PDF, WASM, media); `mime_guess` handles the tail; an unknown
extension is `application/octet-stream`.

An HTML entry's title is its first `<title>`, whitespace-collapsed. A missing title falls back to the
URL, which the writer applies.

## Main page

1. `index.html` when it exists;
2. otherwise the shallowest HTML page, ties broken lexicographically;
3. when the chosen page is not `index.html` and the mirror has more than one HTML page, a synthetic
   `index.html` is generated, listing pages by title (500-link cap, HTML-escaped, script-free), and
   that becomes the main page.

The main page is recorded in the archive header and in a `W/mainPage` redirect. A mirror with no HTML
has no main page, and that is a valid archive.

## Metadata

Always written:

| key | value |
|---|---|
| `Title` | `--title`, else the main page's `<title>`, else the host directory name |
| `Name` | host directory name |
| `Language` | `--language`, default `eng` |
| `Description` | `--description`, else `Offline mirror of <host>, cloned by ferret.` |
| `Creator` / `Publisher` | `ferret` |
| `Date` | `--date`; the CLI supplies today |
| `Source` | host directory name |
| `Scraper` | `ferret <version>` |
| `Counter` | `mime=count;…`, sorted |
| `Illustrator_48x48@1` | the site icon as a 48×48 PNG, when the mirror has one |

`Date` is omitted when the caller passes an empty string. The library never reads a clock, which is
what makes a pack reproducible.

## Determinism and compression

Entries are sorted by `namespace || url`; the MIME list follows first-seen order over that sort; the
UUID hashes each entry's key, length and bytes. Packing the same mirror twice with the same options
produces the same bytes.

Text MIME types are packed into zstd clusters, everything else is stored. `--no-compress` stores
every cluster raw. The archive remains readable either way.

## Writing

The archive is written to a temporary file in the destination directory, synced, then renamed. A
failed pack leaves no partial archive. On Unix the final file is mode 0644; `NamedTempFile`'s
temporary 0600 mode is not the archive's mode.

## Self-contained binary

`--format binary` writes the base executable, then the ZIM, then a 24-byte trailer:

```
"FERROFF1" ++ u64-le(archive length) ++ "FERROFF1"
```

The magic at both ends means a stray copy inside the base binary cannot be mistaken for the real
trailer. ELF/PE/Mach-O loaders ignore trailing bytes, so the result still runs on the target OS. The
default base is the running `ferret`; `--base` names another one. The output is written atomically and
mode 0755 on Unix. At startup `ferret` checks its own tail before parsing arguments; a packed binary is
the site, so it opens the embedded archive in the viewer and ignores the CLI.

## Desktop bundles

`--app` wraps the self-contained viewer for the base executable's OS:

| base | output | contents |
|---|---|---|
| ELF | `<name>.AppDir` | `AppRun`, `<exec>.desktop`, `<exec>.png` and `.DirIcon` when the mirror has an icon |
| Mach-O | `<name>.app` | `Contents/MacOS/<exec>`, `Info.plist`, `PkgInfo`, `Resources/icon.icns` |
| PE | refused | a Windows `.exe` is already the app; use `--format binary` |

`--name`, `--identifier`, `--version` and `--comment` fill the launcher metadata. `--base` selects the
platform; without it the running executable is inspected by magic bytes. The `.AppDir` is ready for
`appimagetool`, but this build does not invoke it.

## Incremental repacks

`--incremental` keeps `<out>.ferretcache`, a content-addressed sidecar of compressed text clusters.
Each cluster is keyed by SHA-256 of its uncompressed data; a repack reuses the bytes of an unchanged
cluster and zstd-compresses only the new ones. The archive is byte-identical to a fresh pack, and the
summary reports reused/compressed counts. A corrupt or missing sidecar is ignored; a failed pack does
not leave a half-updated cache.

## What is not here

- A full-text search index (`Xapian`/`title/xapian`). Browsing works in a ZIM reader; in-reader search
  is the reader's own index, which this pack does not build.
- Invoking `appimagetool`. The ZIM favicon and bundle icon files are written.
- XZ output and invoking `appimagetool`.
- Byte-for-byte parity with kage. The format is the contract, not another writer's output.

## Acceptance

| pin | means |
|---|---|
| `testdata/mirrors/mini` packs and every page/asset is readable | the walk and MIME path |
| `_ferret/state.json` is absent from the archive | state is private |
| a mirror without `index.html` but with two pages gets a synthetic index | the main-page rule |
| two packs of one mirror are byte-identical | determinism |
| `--no-compress` still round-trips | the stored-cluster path |
| a failed output leaves no partial archive | atomic write |
| the archive is read back by kage's Go ZIM reader | an independent implementation agrees on the layout |
