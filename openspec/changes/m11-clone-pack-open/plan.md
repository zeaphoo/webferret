# Implementation plan — clone / pack / open

This is the detailed plan behind the proposal and the specs. It exists because the reference is not
small: kage's relevant Go code (excluding its vendored CDP driver) is about 6,800 lines, and a Rust
implementation of the same behaviour is a 6,000–8,000-line change once tests are counted. That is too
much for one review, so this plan splits the work into three **apply-able slices** with independent
acceptance gates.

## 1. What the reference actually costs

| kage package | non-test LOC | do we port it? | note |
|---|---:|---|---|
| `internal/rod/` (CDP driver) | ~5,100 | **no** | `chromiumoxide` already does this |
| `browser/pool.go` | 676 | partially | render, settle, doctype, non-HTML detection, scroll, download deny |
| `clone/` | 1,208 | yes | run loop, frontier, stats, sitemap |
| `urlx/` | 436 | yes | URL ↔ path, scope, registrable domain |
| `asset/` | 415 | yes | HTML/CSS rewrite, downloader, policy |
| `sanitize/` | 517 | yes | script/handler/metadata removal |
| `zim/` | 990 | yes | writer + reader + format |
| `pack/` | 1,556 | mostly | ZIM build and handlers; no desktop bundle |
| `robots/` | 218 | reuse | webferret already has a parser; add sitemaps |
| `cli/` | 816 | subset | clone/pack/open flags; no app flags, no parquet |
| viewer / webview | ~150 | no | browser launch is enough |
| **relevant total** | **~6,800** | **~5,600** | |

Rust estimate, including unit and integration tests:

| slice | source | tests | total |
|---|---:|---:|---:|
| A: ZIM + pack + open | 2,300 | 1,500 | 3,800 |
| B: clone pipeline (single-page loop) | 2,000 | 1,300 | 3,300 |
| C: clone crawl (concurrency, resume, sitemap, loop test) | 1,500 | 1,000 | 2,500 |
| **total** | **5,800** | **3,800** | **~9,600** |

The estimates are for orientation, not a promise. The important number is the slice boundary: each
slice ends with a command that works and a test that proves it.

## 2. Delivery slices

### Slice A — an offline archive exists (`ferret pack`, `ferret open`)

**Scope:** `ferret-zim` (writer + reader), `ferret-pack` (walk, metadata, main page, handlers),
`ferret open` and `ferret pack` CLI, a checked-in fixture mirror.

**Why first:** it has no browser dependency, no network dependency, and it produces the artifact the
clone is for. It also forces the ZIM format to be correct before a crawler depends on it.

**Exit criteria:**
- `cargo test -p ferret-zim -p ferret-pack` green;
- `ferret pack testdata/mirrors/mini` writes a ZIM;
- `ferret open <that.zim>` serves every page and asset;
- packing the same mirror twice is byte-identical;
- the archive opens in a ZIM reader in the manual check.

**Review gate:** the format bytes are reviewed separately from the crawler. If the archive is wrong,
everything downstream is wrong.

### Slice B — one page becomes a safe local page (`ferret clone` with a bounded crawl)

**Scope:** `ferret-clone::urlmap`, `rewrite`, `sanitize`, `asset` policy, `frontier`, `render`
seam, `cloner` **sequentially** (one page at a time), `ferret clone` CLI, fixture page source and a
local HTTP fixture site.

**Why second:** all the correctness risk is here — URL mapping, reference rewriting, script removal,
asset policy, path safety — and none of it needs concurrency. A single-threaded loop makes failures
reproducible.

**Exit criteria:**
- `ferret clone` writes a mirror from a local fixture site;
- every fixture page is script-free, every reference resolves locally, every skipped asset is named;
- the URL-map table, rewrite fixtures, asset-policy tests and frontier tests pass;
- a browser-less `--no-render` clone works; the default browser path is wired but not required for
  the offline test.

**Review gate:** a security review of the sanitizer and the path mapping. This is the slice where a
mistake writes an executable page or a file outside the mirror.

### Slice C — it scales (`ferret clone` on a real site)

**Scope:** the coordinator with two `JoinSet`s, asset/page concurrency, resume/refresh/force,
sitemap seeding, progress and failure summary, end-to-end `clone → pack → open` test, docs.

**Why third:** concurrency is an optimisation of a loop that already works; resume is a persistence
layer over a frontier that already works. Both are easier to get right once the single-threaded
behaviour is pinned.

**Exit criteria:**
- a bounded crawl of a real static site completes and resumes after Ctrl-C;
- `--max-pages`, `--max-depth`, `--refresh`, `--force`, `--no-resume` behave as specified;
- the offline loop test covers clone → pack → open;
- `cargo test --workspace`, clippy, and `openspec validate --strict` pass.

**Review gate:** a live run against one real site, recorded with its page/asset counts and failures.

If smaller reviews are preferred, these three slices can become three OpenSpec changes (`m11a`, `m11b`,
`m11c`) without changing the specs; the current change's tasks are already grouped this way.

## 3. Dependency graph

```
                         ┌──────────────┐
                         │ ferret-zim   │  (slice A)
                         └──────┬───────┘
                                │
                    ┌───────────┴───────────┐
                    │                       │
             ┌──────▼──────┐         ┌──────▼──────┐
             │ ferret-pack │         │ ferret-clone│  (slice B)
             │ pack + serve│         │ urlmap      │
             └──────┬──────┘         │ rewrite     │
                    │                │ sanitize    │
                    │                │ asset       │
                    │                │ frontier    │
                    │                └──────┬──────┘
                    │                       │
                    │                ┌──────▼──────┐
                    │                │  cloner     │  (slice C)
                    │                │  coordinator│
                    │                └──────┬──────┘
                    └───────────┬───────────┘
                                │
                         ┌──────▼──────┐
                         │ ferret-cli  │
                         └─────────────┘
```

Shared prerequisites (do before slice A or in parallel):

1. `ferret-http`: a per-request byte cap (`get_with_cap`) for assets, so an asset's 25 MiB cap does
   not inherit the page cap.
2. `ferret-fetch::browser`: the render options slice B needs (doctype, non-HTML detection, scroll,
   download deny), because a clone cannot use a renderer that drops the doctype or downloads a PDF
   into the user's Downloads directory.
3. `ferret-config`: mirror root, reserved name, clone defaults.
4. `ferret-fetch::robots`: expose `sitemaps()`.

## 4. Module-level work breakdown

### 4.1 `ferret-zim` (slice A)

**Files**

```
crates/ferret-zim/Cargo.toml
crates/ferret-zim/src/lib.rs
crates/ferret-zim/src/format.rs
crates/ferret-zim/src/writer.rs
crates/ferret-zim/src/reader.rs
crates/ferret-zim/src/codec.rs
crates/ferret-zim/tests/roundtrip.rs
```

**Public types**

```rust
pub const MAGIC: u32 = 0x044D_495A;
pub const MAJOR_VERSION: u16 = 5;
pub const MINOR_VERSION: u16 = 1;
pub const HEADER_LEN: usize = 80;

pub mod ns {
    pub const CONTENT: u8 = b'C';
    pub const METADATA: u8 = b'M';
    pub const WELL_KNOWN: u8 = b'W';
}

pub struct Header { /* uuid, counts, five positions, main_page, layout_page, checksum_pos */ }
pub struct Writer { /* entries, index, main_key, no_compress */ }
pub struct Reader<S: Source> { /* source, header, mimes, cluster cache */ }

pub trait Source {
    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize>;
    fn len(&self) -> u64;
}
```

`File` and `&[u8]` get `Source` implementations (the latter for tests; a section source comes with
the later binary format).

**Writer algorithm, in order**

1. Normalise each entry: empty title → url, empty MIME → `application/octet-stream`; a later add
   with the same `(namespace, url)` replaces the earlier one **in place**.
2. Sort entries by `[namespace] || url.as_bytes()` and assign URL indices.
3. Resolve redirect target keys to indices; a missing target is an error naming both keys.
4. Build the MIME list in first-seen order over non-redirect entries.
5. Pack clusters: text MIME types into zstd clusters, everything else stored; cap at 2 MiB; a single
   blob larger than the cap gets its own cluster.
6. Encode directory entries in URL order: 16-byte head (mime u16, 0, namespace byte, cluster u32,
   blob u32) + URL NUL + title NUL; redirects use the 12-byte form with `0xFFFF` and a target index.
7. Assign absolute positions: header, MIME list, URL pointers, title pointers, cluster pointers,
   directory entries, clusters, checksum.
8. Encode title pointers: entries sorted by `[namespace] || title`, ties by URL index.
9. Encode the header; `main_page` is `0xFFFFFFFF` when unset.
10. Write every section through an MD5 hasher, then append the digest.

**Reader algorithm**

1. Read and validate the 80-byte header; reject a bad magic, an inconsistent offset order, or a
   checksum position beyond the file.
2. Read the NUL-terminated MIME list between `mime_list_pos` and `url_ptr_pos`.
3. `dirent_at(index)` reads the URL pointer, then a 512-byte window that grows if the URL or title is
   not NUL-terminated; parse the 16- or 12-byte head and the two strings.
4. `get(ns, url)` binary-searches the URL order by `[ns] || url`, following redirects up to 16 hops.
5. `blob_data(cluster, blob)` reads the cluster bounds from the cluster pointer list, decompresses
   the cluster, reads the `(blob, blob+1)` offsets (u32, or u64 when bit 4 of the info byte is set),
   and copies the slice. Decompressed clusters are cached in `Mutex<HashMap<u32, Arc<Vec<u8>>>>`.
6. XZ clusters are accepted on read; this writer never emits them.

**Edge cases to test**

- empty archive (no entries, no clusters, no main page);
- one entry, one cluster, title = URL fallback;
- redirect chain and redirect loop;
- MIME list first-seen order;
- text and binary clusters, and a blob larger than 2 MiB;
- `--no-compress` round-trip;
- declaration order vs URL order vs title order;
- byte-identical double write and UUID change on one byte;
- truncated header, truncated cluster, bad offsets.

### 4.2 `ferret-clone::urlmap` (slice B)

**Public API**

```rust
pub enum Kind { Page, Asset }

pub struct Scope {
    pub include_subdomains: bool,
    pub prefix: Option<String>,
    pub exclude: Vec<String>,
}

pub struct UrlMap {
    seed_host: String,
    seed: Url,
    reserved: String,
    scope: Scope,
}

impl UrlMap {
    pub fn parse_seed(input: &str) -> Result<Url, UrlMapError>;
    pub fn normalize(&self, base: &Url, raw: &str) -> Result<Url, UrlMapError>;
    pub fn in_scope(&self, url: &Url) -> bool;
    pub fn page_path(&self, url: &Url) -> PathBuf;
    pub fn asset_path(&self, url: &Url) -> PathBuf;
    pub fn relative(&self, from_file: &Path, to_file: &Path) -> String;
    pub fn likely_page(url: &Url) -> bool;
    pub fn same_registrable_domain(&self, url: &Url) -> bool;
}
```

**Normalisation rules**

- A bare host is `https://` + input; empty or hostless input is an error.
- Lowercase scheme and host; drop `:80`/`:443` when they are the scheme's default.
- Drop the fragment; a fragment-only reference is not crawlable.
- Refuse `javascript:`, `mailto:`, `tel:`, `data:`, `blob:`, `about:`, `ftp:`, `sms:`.
- Clean the path; keep a trailing slash when the original had one; `/a/../b` becomes `/b`.
- Keep the query, but percent-encode bytes that are illegal in a query while leaving existing `%XX`
  escapes and query sub-delimiters alone.

**Page path**

```
path := trim(url.path(), '/')
if path == ""                      -> "index.html"
if path == "index.html"|"index.htm" -> "" (collapses to the directory)
if path ends "/index.html"|"/index.htm" -> strip the index part
leaf := "index.html" + querySuffix
if host != seed_host                -> "<host>/" + dir + "/" + leaf
else                                -> dir + "/" + leaf
```

`querySuffix` is `""` for no query, otherwise `__q-<first 6 hex of sha256(raw_query)>` inserted
before the extension of `index.html`.

**Asset path**

```
"<reserved>/<host>/<dir>/<name>[@__q-hash][.ext]"
```

A path ending in `/` or empty becomes `index`; the query hash goes before the extension.

**Path safety**

- Decode each URL path segment exactly once, then encode characters that are illegal in a filename;
  a `%2F` never becomes a separator.
- Reject `.` and `..` segments; join to the root and verify the result still starts with the root.
- A segment over 200 bytes is truncated at a UTF-8 boundary and given `__h-<8 hex>` before the
  extension, so two long URLs do not collapse.
- A case-insensitive filesystem cannot fold `/A` and `/a` onto one file: uppercase segments get a
  stable `__c-` suffix.

**Tests** (table-driven, no I/O)

| input | expected |
|---|---|
| `example.com` | seed `https://example.com/` |
| `/`, `/index.html`, `/docs/`, `/docs`, `/docs/index.html` | two pages, not five |
| `?a=1` and `?a=2` | distinct files, stable hashes |
| `https://sub.example.com/x` | `sub.example.com/x/index.html` |
| `https://cdn.example.net/a.css` | `_ferret/cdn.example.net/a.css` |
| `/../../etc/passwd` | rejected |
| a 300-byte segment | truncated + stable suffix |
| `mailto:` / `javascript:` / `#frag` | refused |

### 4.3 `ferret-clone::rewrite` and `sanitize` (slice B)

**Transform pipeline**

```rust
pub struct RewriteOutcome {
    pub html: String,
    pub pages: Vec<Url>,
    pub assets: Vec<AssetRef>,
    pub report: SanitizeReport,
}

pub fn rewrite(html: &str, page_url: &Url, base: Option<&Url>, map: &UrlMap,
               policy: &AssetPolicy) -> Result<RewriteOutcome, RewriteError>;
```

One `lol_html` pass, with these handlers:

| handler | action |
|---|---|
| `element!("base")` | record `href` into a shared cell, remove the element |
| `element!("a, area")` | rewrite `href` as page-or-asset |
| `element!("iframe, frame")` | rewrite `src` as page-or-asset |
| `element!("link")` | if `rel` contains a downloadable token, rewrite `href` as asset |
| `element!("img, source")` | rewrite `src`, then each `srcset` candidate |
| `element!("video")` | rewrite `src` and `poster` |
| `element!("audio, track, embed")` | rewrite `src` |
| `element!("object")` | rewrite `data` |
| all elements | rewrite `style`; strip `on*`; neutralise `javascript:` |
| `element!("script, noscript")` | remove; `--keep-noscript` unwraps the fallback content |
| `element!("meta[http-equiv=refresh]")` | remove |
| `element!("link[rel=preconnect], link[rel=dns-prefetch], link[rel=modulepreload]` | remove |
| `element!("link[rel=preload]")` with `as=script` or `.js` | remove |
| `comments!` | remove `<!--[if ...]>` and `<![endif]-->` |
| `text!("style")` | buffer per element, rewrite CSS on end tag, replace content |
| document end | inject CSP if absent |

The sink is a closure `(Url, Kind) -> String`:

- a page in scope: enqueue the page, return the relative link to its page path;
- an asset `want_asset`: enqueue the asset, return the relative link to its asset path;
- otherwise: return the absolute URL unchanged.

**CSP** (backstop, not the primary removal):

```
default-src 'none'; img-src 'self' data:; style-src 'self' 'unsafe-inline';
font-src 'self' data:; media-src 'self'; script-src 'none'; object-src 'none';
frame-src 'none'; base-uri 'none'; form-action 'none'
```

Remove any existing CSP `<meta>` first, so ours is the one that applies.

**Sanitize report**

Count scripts, handlers, JS URLs, meta refreshes, dead links, conditional comments, base hrefs. The
summary and tests use these counts; a zero count is a useful signal, not decoration.

**Tests** — each is a small HTML fixture asserted by selector, not by whole-document equality:

- script drift: inline `<script>`, `<script src>`, SVG `<script>`, `<noscript>` with markup;
- handler drift: `onclick`, `onload`, `onerror`, namespaced `xlink:href="javascript:"`;
- meta refresh, including a `javascript:` target;
- `<base href>` changes resolution and is removed;
- `srcset` with and without descriptors;
- inline `style=""` and a `<style>` block;
- a stylesheet split across `lol_html` text chunks;
- a `data:` image and a `mailto:` link stay untouched;
- an external link stays absolute.

### 4.4 `ferret-clone::asset` (slice B)

**Policy**

```rust
pub struct AssetPolicy {
    pub same_domain_only: bool,
    pub keep_media: bool,
    pub skip_exts: BTreeSet<String>,
    pub max_bytes: u64,
}

impl AssetPolicy {
    pub fn want(&self, url: &Url) -> bool;
    pub fn reason(&self, url: &Url) -> SkipReason; // same-domain | extension | scheme
}
```

Default skip set: video/audio (`.mp4`, `.m4v`, `.mov`, `.avi`, `.mkv`, `.webm`, `.flv`, `.wmv`,
`.m3u8`, `.ts`, `.mp3`, `.wav`, `.flac`, `.aac`, `.ogg`, `.oga`), installers (`.dmg`, `.pkg`, `.exe`,
`.msi`, `.deb`, `.rpm`, `.appimage`, `.iso`), archives (`.zip`, `.tar`, `.gz`, `.tgz`, `.bz2`, `.xz`,
`.7z`, `.rar`), and `.pdf`.

**Downloader**

```rust
pub struct AssetDownloader { http: HttpClient, policy: AssetPolicy, retries: u8 }
pub struct AssetBytes { pub body: Bytes, pub content_type: Option<String>, pub is_css: bool }
pub enum AssetError { TooLarge, Status(u16), Http(String), Cancelled }
```

- `Content-Length` over the cap: return `TooLarge` before reading a byte.
- Otherwise read at most `cap + 1` bytes; if the body is over, return `TooLarge` and write nothing.
- Retry 403, 408, 425, 429, 5xx and transport errors with 500 ms / 1 s / 2 s backoff; never retry
  404/401/410 or a cancelled context.
- Send `User-Agent`, `Referer`, and a browser-like `Accept`.
- Detect CSS by `Content-Type` or a `.css` path; rewrite CSS references and enqueue them.

`ferret-http` gains `get_with_cap(url, headers, cap)`; `get` keeps the page cap.

**Tests**

- third-party image left remote;
- `.pdf`/`.mp4` skipped by extension, `--keep-media` reverses it;
- `Content-Length` over cap, chunked body over cap, both write nothing;
- 404 no retry, 429 retry, 500 retry;
- `Referer` and UA sent (fixture server records headers);
- CSS references enqueue the font.

### 4.5 `ferret-clone::frontier` (slice B)

**State file**

```json
{
  "version": 1,
  "seed": "https://example.com/",
  "visited": ["index.html", "docs/index.html"],
  "pending": [
    {"kind": "page", "url": "https://example.com/about", "depth": 1},
    {"kind": "asset", "url": "https://example.com/a.css", "referer": "https://example.com/"}
  ]
}
```

- `visited` is a set of page paths (the file key), so a resume skips them without refetching.
- `pending` is typed, so an interrupted run retries an asset whose page was already written.
- Write is temp + rename in the same directory; a load failure is a warning, not fatal.
- `--force` removes the host tree before the run; `--refresh` keeps files but ignores `visited`.
- `--no-resume` neither loads nor writes.

**API**

```rust
pub struct Frontier { /* mutexed sets + queues */ }
pub fn offer_page(&mut self, key: String, url: Url, depth: usize) -> bool;
pub fn offer_asset(&mut self, key: String, url: Url, referer: Url) -> bool;
pub fn mark_page_visited(&mut self, key: &str);
pub fn mark_page_done(&mut self, key: &str);
pub fn mark_asset_done(&mut self, key: &str);
pub fn take_page(&mut self) -> Option<PageItem>;
pub fn take_asset(&mut self) -> Option<AssetItem>;
pub fn save(&self, path: &Path) -> io::Result<()>;
pub fn load(&mut self, path: &Path) -> Result<(), StateError>;
```

**Tests**

- offer twice → one item;
- failed page stays pending;
- robots-skipped page becomes done, not pending;
- page and asset pending both round-trip;
- corrupt JSON is a warning, fresh state continues;
- `--refresh` ignores visited and preserves files.

### 4.6 `ferret-clone::render` (slice B, tightened in C)

**The browser gaps**

`ferret-fetch::browser::session` currently returns `PageContent { final_url, html, status }` and does
not:

- restore the doctype (Chrome's `content()` is the `outerHTML` of `<html>`, so a saved page loses its
  doctype and renders in quirks mode);
- detect that the navigation is not HTML (a PDF or a zip reached through an extensionless link);
- deny downloads, so Chrome never writes a file to the user's Downloads directory;
- scroll for lazy-loaded content;
- expose the main document's content type.

Slice B adds a `RenderOptions` and a richer `PageContent`:

```rust
pub struct RenderOptions {
    pub timeout: Duration,
    pub settle: Duration,
    pub scroll: bool,
    pub allow_downloads: bool, // false for clone
}

pub struct PageContent {
    pub final_url: String,
    pub html: String,
    pub status: Option<u16>,
    pub content_type: Option<String>,
    pub doctype: Option<String>,
}

pub enum RenderError {
    NotHtml { url: String, content_type: String },
    Timeout(String),
    Cdp(String),
}
```

Implementation points, read from kage's `browser/pool.go` and re-expressed for `chromiumoxide`:

- read `document.doctype` (`name`, `publicId`, `systemId`) and rebuild the doctype source form; reject
  names and identifiers that are not printable/legal, so a hostile page cannot inject markup;
- subscribe to `Network.responseReceived` for the first `Document` response and read its MIME type;
  only `text/html`, `application/xhtml+xml`, or an empty type are pages;
- call `Browser.setDownloadBehavior(Deny)` once per session;
- auto-scroll with a budget of `min(render_timeout/2, ...)`, using the same "scroll the real
  scroller, stop after stalls" rule; this is a `Page::evaluate` script, not a Rust loop;
- keep the existing settle loop; do not replace it with a fixed sleep.

**PageSource seam**

```rust
#[async_trait]
pub trait PageSource: Send + Sync {
    async fn render(&self, url: &Url) -> Result<RenderedPage, PageError>;
    async fn close(self: Box<Self>);
}

pub struct BrowserPageSource { session: Arc<BrowserSession>, permits: Semaphore }
pub struct HttpPageSource { http: HttpClient }
pub struct FixturePageSource { pages: HashMap<String, String> } // test-only
```

One `BrowserSession` is launched once and shared; the page-job count bounds concurrent pages. This
matches kage's one-browser/many-pages model and was verified on this host's Chromium.

`HttpPageSource` is `--no-render`: `HttpClient::get`, require an HTML content type, return the body.
It is both a fast path for static docs and the offline test path.

### 4.7 `ferret-clone::sitemap` (slice C, but the parser can land in B)

- `quick-xml` over both `<urlset><url><loc>` and `<sitemapindex><sitemap><loc>`.
- Seed from `robots.txt`'s `Sitemap:` lines plus `https://<host>/sitemap.xml`.
- BFS the index one level, seen-set, 20-second deadline, 1 MiB response cap.
- Each `loc` is normalised, scope-checked, and offered at depth 1.
- A malformed sitemap is a log line, not a failure.

`ferret-fetch::robots` gains `pub fn sitemaps(&self) -> &[String]`; its parser stores `Sitemap:`
lines (they are currently ignored).

### 4.8 `ferret-clone::cloner` (slice B sequential, slice C concurrent)

**Config**

```rust
pub struct CloneConfig {
    pub out_dir: PathBuf,          // <out>/<host> is created
    pub reserved: String,          // default "_ferret"
    pub max_pages: usize,          // 0 = unlimited
    pub max_depth: usize,          // 0 = unlimited
    pub page_workers: usize,       // default 2
    pub asset_workers: usize,      // default 4
    pub max_asset_bytes: u64,      // default 25 MiB
    pub timeout: Duration,
    pub settle: Duration,
    pub scroll: bool,
    pub respect_robots: bool,
    pub crawl_delay: Option<Duration>,
    pub follow_sitemap: bool,
    pub resume: bool,
    pub refresh: bool,
    pub force: bool,
    pub persist: bool,
}
```

**Slice B loop** (single page, then its assets, recursively):

```
load state
seed frontier
while let Some(page) = frontier.take_page():
    render page
    rewrite + sanitize
    write page
    mark visited
    for asset in discovered: download, write, mark done
    for page in discovered: offer
save state
```

This is intentionally not the final loop. It proves the pipeline with reproducible ordering.

**Slice C coordinator**

```
loop {
    fill page_tasks from frontier up to page_workers
    fill asset_tasks from frontier up to asset_workers
    if both empty and both task sets empty { break }
    let outcome = join_next(page_tasks, asset_tasks).await;
    apply outcome:
        page -> frontier.mark_visited; assets/pages offered; stats
        asset -> frontier.mark_asset_done; stats
    if max_pages reached { stop taking pages; keep draining assets }
    if cancel requested { stop taking; abort in-flight; break }
}
save state
```

- Page task: robots check → crawl delay → render → rewrite → write → return discoveries.
- Asset task: policy (again, defence in depth) → download → CSS rewrite → write → return CSS
  discoveries.
- In-run dedup by output path; content dedup by SHA-256 with `std::fs::hard_link` and a write
  fallback.
- Counters: pages, page paths, linked pages, assets, assets skipped, page errors, asset errors,
  robots skipped. Failures are a capped list (100) with kind, URL, referer, reason.
- Cancellation: a `CancellationToken` (or an `AtomicBool` + `Notify`); Ctrl-C sets it, the
  coordinator stops taking work, aborts tasks, saves state.

**Page processing order matters**

1. robots disallow → `mark_done`, count skipped, no fetch.
2. crawl delay → wait before the request, not after.
3. render; `NotHtml` → hand to the asset policy (if wanted, enqueue as asset; else leave remote).
4. resolve base: document `<base>`, else final URL when still in scope, else the enqueued URL.
   Write under the enqueued URL's path so an old link still resolves.
5. rewrite and sanitize; write; mark visited.
6. failures are recorded, and the page **stays pending** so a resume retries it.

**Tests**

- page budget: the fifth URL is not queued;
- depth: a depth-3 link is not queued at `max_depth=2`;
- robots: disallowed page is skipped and marked done;
- a failing page is retried by a second run;
- a 404 asset does not fail the page;
- identical pages hard-link;
- Ctrl-C mid-run leaves a state file with pending work;
- `--force` removes the old tree; `--refresh` overwrites pages in place.

### 4.9 `ferret-pack::pack` (slice A)

**API**

```rust
pub struct PackOptions {
    pub out: Option<PathBuf>,
    pub no_compress: bool,
    pub title: Option<String>,
    pub description: Option<String>,
    pub language: String,      // default "eng"
    pub date: String,          // passed from the CLI, not read from the clock here
    pub scraper_version: String,
}

pub struct PackStats { pub entries: usize, pub clusters: usize, pub bytes: u64 }

pub fn pack(mirror: &Path, opts: &PackOptions) -> Result<PackOutcome, PackError>;
pub fn pack_bytes(mirror: &Path, opts: &PackOptions) -> Result<Vec<u8>, PackError>;
```

**Walk**

- `WalkDir::new(mirror).sort_by_file_name()` for readable failures; the writer sorts by URL anyway.
- Skip directories, symlinks, and `<reserved>/state.json` / `state.json.tmp`.
- Read each file; MIME by extension with a table for the web types (`text/html`, `text/css`,
  `application/javascript`, images, fonts, JSON, XML, PDF) and `mime_guess` as fallback.
- For `text/html`, extract `<title>` with `scraper`; count by MIME.

**Main page**

- `index.html` if present;
- else the shallowest HTML page, ties lexicographic;
- if the result is not `index.html` and there is more than one HTML page, synthesise
  `index.html` (title-sorted, 500-link cap, HTML-escaped, no scripts) and use it.

**Metadata** (always written)

| key | value |
|---|---|
| `Title` | `--title`, else root index `<title>`, else host |
| `Name` | host |
| `Language` | `--language`, default `eng` |
| `Description` | `--description`, else `Offline mirror of <host>, cloned by ferret.` |
| `Creator` / `Publisher` | `ferret` |
| `Date` | `--date` (CLI supplies today) |
| `Source` | host |
| `Scraper` | `ferret <version>` |
| `Counter` | `mime=count;...` sorted |

Plus `W/mainPage` → `C/<main>` when a main page exists.

**Output**

- Default `<mirror-dir-name>.zim`.
- Write to `<out>.tmp-<pid>` in the destination directory, fsync, rename; a failure removes the temp.
- `resolve_mirror`: an existing directory wins; otherwise a bare host joins `config.mirror_dir`;
  anything else is a named error.

**Tests**

- every file becomes an entry; state is excluded;
- MIME table and fallback;
- root index main page; synthetic index when absent; title-sorted;
- metadata present and values;
- deterministic double pack;
- failed write leaves no partial output;
- bare host resolution.

### 4.10 `ferret-pack::serve` and `open` (slice A)

**Handlers** (pure functions, no socket)

```rust
pub struct Response { pub status: u16, pub headers: Vec<(String, String)>, pub body: Vec<u8> }

pub fn archive_response(reader: &zim::Reader<File>, raw_path: &str) -> Response;
pub fn directory_response(root: &Path, reserved: &str, raw_path: &str) -> Response;
```

**Archive handler**

- Strip the query, percent-decode once.
- `/` → if the main page is a `C/` entry, `302 Location: /<main-url>`; else `200` main bytes.
- Else `C/<path>` lookup; hit → 200 with the recorded MIME; miss → 404.
- No directory listing, no range requests, no compression.

**Directory handler**

- Reject a path with a `..` segment; join to the canonical root; canonicalise the result and require
  it to stay under the root (this also refuses symlinks that escape).
- A directory → `index.html`; a missing file → 404.
- `<reserved>/state.json` (and its temp) → 404.
- MIME by extension; read the file; 403 on permission errors, 500 on other I/O errors.

**`open` runtime**

- `--addr 127.0.0.1:0` default; print `http://<addr>` to stderr.
- Detect `.zim` by extension and open a `zim::Reader`; otherwise require a directory.
- Launch the browser with `open` (macOS), `xdg-open` (Linux), `cmd /C start` (Windows); a failed
  launch is a warning, not an error.
- `--no-open` skips it.
- Ctrl-C shuts down the listener; in-flight requests are dropped with the process (same as
  `ferret serve`).
- The route table is only `/` and content paths; `/v1/*` is a 404.

**Tests**

- `/` redirect for a nested main page;
- nested page's relative asset resolves;
- content type per entry;
- unknown path 404;
- directory index;
- traversal and symlink escape refused;
- state 404;
- `/v1/search` 404.

### 4.11 CLI and config (slice A for pack/open, slice B/C for clone)

**Commands**

```
ferret clone <url> [--out DIR] [--reserved NAME] [--max-pages N] [--max-depth N]
    [--workers N] [--asset-workers N] [--max-asset-mb N] [--keep-media]
    [--skip-ext EXT]... [--all-asset-hosts] [--timeout SECS] [--settle MS]
    [--render-timeout SECS] [--scroll] [--keep-noscript] [--mobile]
    [--keep-overlays] [--hide-selector CSS]... [--browser-pages N] [--chrome PATH] [--headful]
    [--control-url URL]
    [--subdomains] [--scope-prefix PATH] [--exclude PATH]... [--no-robots]
    [--crawl-delay SECS] [--no-sitemap] [--refresh] [--force] [--no-resume]
    [--no-render] [--quiet]

ferret pack <mirror|host> [--out FILE] [--format zim|binary] [--base FILE]
    [--reserved NAME] [--title T] [--description D] [--language L]
    [--date YYYY-MM-DD] [--no-compress] [--index] [--incremental]

ferret open <mirror-dir|file.zim> [--addr HOST:PORT] [--reserved NAME] [--no-open]
```

- stdout stays empty for `clone` (progress and summary go to stderr), matching the repo's rule that
  stdout is the machine channel.
- `pack` and `open` print a human line to stderr; they do not grow the JSON tool contract.
- `pack`/`open` do not add `--json` in this change; if a script wants it later, it is a separate,
  additive change.

**Config additions**

`mirror_dir`, `clone_reserved`, `clone_page_workers`, `clone_asset_workers`,
`clone_max_asset_bytes`; all overridable by `FERRET_*` and present in `ferret config` output.

### 4.12 Docs (throughout, finalised in C)

- `docs/spec/clone.md`: scope, render, rewrite, asset policy, path map, resume, failures, limitations.
- `docs/spec/pack.md`: layout, determinism, metadata, main page, compression, refusals.
- `docs/spec/open.md`: archive vs directory, redirect, state privacy, loopback, difference from serve.
- `docs/spec/README.md` table and `openspec/config.yaml` stage ledger.
- No change to `docs/protocol.md`: the eight tools are untouched.

## 5. Contracts

### 5.1 `state.json`

Stable, versioned, and readable by a human:

```json
{
  "version": 1,
  "seed": "https://example.com/",
  "visited": ["index.html"],
  "pending": [
    {"kind": "page", "url": "https://example.com/docs", "depth": 1},
    {"kind": "asset", "url": "https://example.com/a.css", "referer": "https://example.com/"}
  ]
}
```

Unknown fields are ignored; a missing file is a fresh run; a version above 1 is a warning and a fresh
run, never a silent partial resume.

### 5.2 ZIM metadata

See 4.9. `Date` is the only value that can differ between runs; the CLI passes it, the library does
not read a clock.

### 5.3 Summary format

`clone` writes one line to stderr on completion:

```
done /home/me/.ferret/mirrors/example.com
  pages 42  assets 118  skipped 3  errors 1
  open ferret open /home/me/.ferret/mirrors/example.com
```

Failures follow, capped at 100, each with reason, URL, and referer when known.

## 6. Test matrix

| layer | files | count target | runs offline |
|---|---|---:|---|
| ZIM format/round-trip | `ferret-zim/src/*`, `tests/roundtrip.rs` | 20 | yes |
| URL map/scope/path safety | `ferret-clone/src/urlmap.rs` | 18 | yes |
| HTML rewrite/sanitize | `ferret-clone/src/rewrite.rs`, `src/sanitize.rs` | 18 | yes |
| asset policy/downloader | `ferret-clone/src/asset.rs` | 10 | yes (fixture server) |
| frontier/state | `ferret-clone/src/frontier.rs` | 8 | yes |
| render seam | `ferret-clone/src/render.rs` | 5 | yes |
| sitemap | `ferret-clone/src/sitemap.rs` | 5 | yes |
| cloner | `ferret-clone/src/cloner.rs`, `tests/clone_fixture.rs` | 12 | yes (fixture source) |
| pack | `ferret-pack/src/pack.rs` | 12 | yes |
| serve/open | `ferret-pack/src/serve.rs` | 12 | yes |
| end-to-end | `ferret-pack/tests/offline_loop.rs` | 4 | yes |
| config | `ferret-config/src/lib.rs` | 3 | yes |
| CLI help/flags | `ferret-cli` | 3 | yes |

The browser path is covered by the existing `browser-session` tests plus a manual live check; the
fixture `PageSource` proves the post-render pipeline, and the real `BrowserPageSource` is a thin
adapter over the session extensions in 4.6.

## 7. Review gates

| gate | after | what must be true |
|---|---|---|
| G1 | `ferret-zim` | double write is byte-identical; reader reads every entry; format tests reviewed |
| G2 | pack + serve | a fixture mirror packs and serves; `/` redirect works; state is private |
| G3 | urlmap + rewrite | path table and sanitizer fixtures reviewed as a security surface |
| G4 | single-page clone | fixture site clones; no script, no external/local mismatch; assets honoured |
| G5 | coordinator | budget/depth/robots/resume; a live crawl recorded |
| G6 | close-out | workspace tests, clippy, `openspec validate --strict`, spec/code in sync |

## 8. Risks and open questions

| risk | decision |
|---|---|
| `lol_html` text chunking loses a `<style>` body | buffer per element on `on_end_tag`; fixture pins it; fallback is `html5ever` + rcdom behind `rewrite.rs` |
| one browser process and N pages is not `Sync` | verified: `BrowserSession::fetch_html` takes `&self`, and the shared `Arc<BrowserSession>` compiles and runs; no fallback needed |
| doctype reconstruction is wrong for quirks-mode pages | reproduce the exact doctype; a page with none stays without one |
| a saved page is still executable through an unknown carrier | denylist + CSP backstop; add a fixture whenever a carrier is found |
| case-insensitive filesystem collision | uppercase segments get a stable `__c-` hash suffix, tested as a path-table pin |
| SSRF redirect hops | inherited limitation of `fetch`, stated in `clone.md`; the literal and resolved guards run before the first request |
| ZIM compatibility | unit-pin the format bytes; manual Kiwix check at G2; no full-text index claimed |
| cross-platform filenames | segment truncation and illegal-character encoding in `urlmap`; tested as a table |
| clone and crawl drift on politeness | clone imports `robots` and uses the same `Crawl-delay`; a test pins it |
| the test suite has no browser | fixture `PageSource` + `--no-render`; the browser path is explicitly manual, not pretended |

Open questions to settle during slice A/B, not before:

1. Does the ZIM reader need to support archives from other writers (XZ, extended clusters) in this
   change, or only round-trip our own? **Implemented: our own + `compNone`/`compZstd`; XZ is accepted
   on read.**
2. Is the synthetic index's 500-link cap enough for a large docs mirror? **Plan: yes for v1; a
   paged index is a follow-up.**
3. Should `--no-render` be documented as a first-class mode or a test escape hatch? **Plan: both,
   because a static docs site is a real use case.**
4. Does `ferret open` need a `--port` flag separate from `--addr`? **Plan: no; `--addr` covers it.**
5. Is the mirror root under `$FERRET_DATA_DIR` or a user-chosen `~/data/ferret`? **Plan:
   `$FERRET_DATA_DIR/mirrors`, because the rest of the state already lives there and `FERRET_DATA_DIR`
   is the documented relocation knob.**

## 9. Definition of done

- `ferret clone`, `ferret pack`, `ferret open` all work from the CLI.
- `cargo test --workspace` passes with no new network dependency.
- `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets` passes.
- `openspec validate m11-clone-pack-open --strict` passes.
- The three specs match the code; the known limitations are written down, not discovered later.
- The eight-tool MCP/REST contract and the snapshot corpus are unchanged.
- A real site has been cloned, packed, and opened once, and the result is recorded in the change's
  outcome.
