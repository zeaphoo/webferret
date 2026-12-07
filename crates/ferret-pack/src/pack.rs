//! Turn a mirror directory into one ZIM archive.
//!
//! The walk is deliberately boring: every regular file becomes a `C/` entry, its MIME type comes
//! from its extension, and an HTML page's `<title>` becomes the entry title. The one piece of
//! judgement is the main page: the root `index.html` if present, else the shallowest HTML page, and a
//! synthetic index when a mirror has HTML but no root index at all.

use std::collections::{BTreeMap, HashMap};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use ferret_zim::{Writer, codec, ns};
use scraper::{Html, Selector};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::mime;

/// How many pages a synthetic index lists before summarising the remainder.
const SYNTHETIC_INDEX_LIMIT: usize = 500;

/// Options for one pack.
#[derive(Debug, Clone)]
pub struct PackOptions {
    /// Output path. `None` means `<mirror-base>.zim` in the current directory.
    pub out: Option<PathBuf>,
    /// Store every cluster raw.
    pub no_compress: bool,
    /// Archive title. `None` uses the main page's `<title>`, then the host directory name.
    pub title: Option<String>,
    /// Archive description. `None` uses a line derived from the host.
    pub description: Option<String>,
    /// Archive language code.
    pub language: String,
    /// Archive date, `YYYY-MM-DD`. Passed in by the CLI so packing has no clock.
    pub date: String,
    /// Version recorded in `M/Scraper`.
    pub scraper_version: String,
    /// Reserved directory inside the mirror. Its `state.json` is not published.
    pub reserved: String,
    /// Build a private Tantivy full-text index and store it under `X/ferret/tantivy`.
    pub index: bool,
    /// Reuse compressed clusters from a sidecar cache.
    pub incremental: bool,
    /// Explicit cache path; `None` derives `<out>.ferretcache` when incremental.
    pub cache_path: Option<PathBuf>,
}

impl Default for PackOptions {
    fn default() -> Self {
        Self {
            out: None,
            no_compress: false,
            title: None,
            description: None,
            language: "eng".to_string(),
            date: String::new(),
            scraper_version: format!("ferret {}", env!("CARGO_PKG_VERSION")),
            reserved: "_ferret".to_string(),
            index: false,
            incremental: false,
            cache_path: None,
        }
    }
}

/// What one pack produced.
#[derive(Debug, Clone)]
pub struct PackOutcome {
    /// The archive path.
    pub path: PathBuf,
    /// Counts and byte size.
    pub stats: PackStats,
}

/// Counts from a pack.
#[derive(Debug, Clone, Default)]
pub struct PackStats {
    /// Directory entries written, metadata included.
    pub entries: usize,
    /// Archive size in bytes.
    pub bytes: u64,
    /// Entries by MIME type, including a synthetic index.
    pub mime_counts: BTreeMap<String, usize>,
    /// Text clusters whose compressed bytes came from the sidecar cache.
    pub clusters_reused: usize,
    /// Text clusters compressed on this run.
    pub clusters_compressed: usize,
    /// HTML pages added to the private full-text index.
    pub indexed_pages: usize,
}

/// A content-addressed sidecar of compressed clusters.
#[derive(Debug, Default)]
struct ClusterCache {
    entries: HashMap<[u8; 32], Vec<u8>>,
    reused: usize,
    compressed: usize,
}

impl ClusterCache {
    fn load(path: &Path) -> Self {
        let Ok(data) = std::fs::read(path) else {
            return Self::default();
        };
        if data.len() < 8 || &data[..8] != b"FERCLST1" {
            return Self::default();
        }
        let mut cache = Self::default();
        let mut at = 8;
        while at + 36 <= data.len() {
            let mut hash = [0u8; 32];
            hash.copy_from_slice(&data[at..at + 32]);
            let length =
                u32::from_le_bytes(data[at + 32..at + 36].try_into().expect("four bytes")) as usize;
            at += 36;
            if at + length > data.len() {
                break;
            }
            cache.entries.insert(hash, data[at..at + length].to_vec());
            at += length;
        }
        cache
    }

    fn compress(&mut self, data: &[u8]) -> ferret_zim::Result<Vec<u8>> {
        let mut digest = Sha256::new();
        digest.update(data);
        let hash: [u8; 32] = digest.finalize().into();
        if let Some(compressed) = self.entries.get(&hash) {
            self.reused += 1;
            return Ok(compressed.clone());
        }
        let compressed = codec::encode(data)?;
        self.compressed += 1;
        self.entries.insert(hash, compressed.clone());
        Ok(compressed)
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let mut entries: Vec<_> = self.entries.iter().collect();
        entries.sort_by_key(|(hash, _)| *hash);
        let mut data = Vec::new();
        data.extend_from_slice(b"FERCLST1");
        for (hash, compressed) in entries {
            data.extend_from_slice(hash);
            let length = u32::try_from(compressed.len()).map_err(io::Error::other)?;
            data.extend_from_slice(&length.to_le_bytes());
            data.extend_from_slice(compressed);
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let temp = PathBuf::from(format!("{}.tmp", path.display()));
        std::fs::write(&temp, data)?;
        std::fs::rename(temp, path)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn cache_path(options: &PackOptions, out: &Path) -> Option<PathBuf> {
    options.cache_path.clone().or_else(|| {
        options
            .incremental
            .then(|| PathBuf::from(format!("{}.ferretcache", out.display())))
    })
}

/// Everything that can go wrong while packing.
#[derive(Debug, thiserror::Error)]
pub enum PackError {
    /// The path does not exist.
    #[error("mirror {0} does not exist")]
    Missing(PathBuf),
    /// The path exists but is not a directory.
    #[error("mirror {0} is not a directory")]
    NotADirectory(PathBuf),
    /// A file or directory could not be read.
    #[error("i/o error at {path}: {source}")]
    Io {
        /// The path being read or written.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: io::Error,
    },
    /// Walking the mirror failed.
    #[error("could not walk the mirror: {0}")]
    Walk(#[from] walkdir::Error),
    /// The archive writer refused the entries.
    #[error("could not build the archive: {0}")]
    Zim(#[from] ferret_zim::Error),
    /// The private full-text index could not be built.
    #[error("{0}")]
    Index(#[from] crate::index::IndexError),
    /// The output could not be written atomically.
    #[error("could not write {path}: {message}")]
    Output {
        /// The output path.
        path: PathBuf,
        /// What went wrong.
        message: String,
    },
}

/// Pack `mirror` into `opts.out`, or the default name, writing atomically.
pub fn pack(mirror: &Path, opts: &PackOptions) -> Result<PackOutcome, PackError> {
    let mirror = absolute_mirror(mirror)?;
    let out = opts.out.clone().unwrap_or_else(|| default_output(&mirror));
    let (bytes, mut stats) = pack_bytes_with_out(&mirror, opts, Some(&out))?;
    write_atomic(&out, &bytes)?;
    stats.bytes = bytes.len() as u64;
    Ok(PackOutcome { path: out, stats })
}

/// Pack `mirror` and return the archive in memory, for the embedded-binary and app formats.
pub fn pack_bytes(mirror: &Path, opts: &PackOptions) -> Result<(Vec<u8>, PackStats), PackError> {
    let mirror = absolute_mirror(mirror)?;
    pack_bytes_with_out(&mirror, opts, opts.out.as_deref())
}

fn pack_bytes_with_out(
    mirror: &Path,
    opts: &PackOptions,
    out: Option<&Path>,
) -> Result<(Vec<u8>, PackStats), PackError> {
    let (mut writer, mut stats) = build_writer(mirror, opts)?;
    if opts.index
        && let Some(index) = crate::index::build(mirror)?
    {
        stats.indexed_pages = index.pages;
        writer.add_content(
            ns::SEARCH,
            crate::index::ENTRY_PATH,
            "Full-text index",
            crate::index::ENTRY_MIME,
            index.zip,
        );
    }
    let cache_path = out.and_then(|out| cache_path(opts, out));
    let cache = cache_path
        .as_ref()
        .map(|path| Arc::new(Mutex::new(ClusterCache::load(path))));
    if let Some(cache) = &cache {
        let compressor = Arc::clone(cache);
        writer.set_compress(move |data| lock(&compressor).compress(data));
    }
    let bytes = writer.to_bytes()?;
    if let (Some(cache), Some(path)) = (&cache, &cache_path) {
        let cache = lock(cache);
        stats.clusters_reused = cache.reused;
        stats.clusters_compressed = cache.compressed;
        cache.save(path).map_err(|source| PackError::Io {
            path: path.clone(),
            source,
        })?;
    }
    stats.bytes = bytes.len() as u64;
    Ok((bytes, stats))
}

/// Resolve a command-line mirror argument: an existing directory, or a name under `mirror_root`.
pub fn resolve_mirror(arg: &str, mirror_root: &Path) -> Result<PathBuf, PackError> {
    let direct = PathBuf::from(arg);
    if direct.is_dir() {
        return Ok(direct);
    }
    if direct.exists() {
        return Err(PackError::NotADirectory(direct));
    }
    let candidate = mirror_root.join(arg);
    if candidate.is_dir() {
        return Ok(candidate);
    }
    Err(PackError::Missing(direct))
}

/// The default archive name for a mirror: `<directory-name>.zim`.
#[must_use]
pub fn default_output(mirror: &Path) -> PathBuf {
    let name = mirror
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mirror".to_string());
    PathBuf::from(format!("{name}.zim"))
}

fn absolute_mirror(mirror: &Path) -> Result<PathBuf, PackError> {
    if !mirror.exists() {
        return Err(PackError::Missing(mirror.to_path_buf()));
    }
    if !mirror.is_dir() {
        return Err(PackError::NotADirectory(mirror.to_path_buf()));
    }
    Ok(mirror.to_path_buf())
}

fn build_writer(mirror: &Path, opts: &PackOptions) -> Result<(Writer, PackStats), PackError> {
    let mut writer = Writer::new();
    writer.set_no_compress(opts.no_compress);

    let mut html_pages: Vec<(String, String)> = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let state_file = format!("{}/state.json", opts.reserved);
    let state_temp = format!("{}/state.json.tmp", opts.reserved);

    let walker = WalkDir::new(mirror).sort_by_file_name();
    for entry in walker {
        let entry = entry?;
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let rel = path
            .strip_prefix(mirror)
            .map_err(|_| PackError::Io {
                path: path.to_path_buf(),
                source: io::Error::other("path escaped the mirror root"),
            })?
            .to_string_lossy()
            .replace('\\', "/");
        if rel == state_file || rel == state_temp {
            continue;
        }

        let data = std::fs::read(path).map_err(|source| PackError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mime_type = mime::for_path(&rel);
        let title = if mime_type == "text/html" {
            html_title(&data)
        } else {
            String::new()
        };
        if mime_type == "text/html" {
            html_pages.push((rel.clone(), title.clone()));
        }
        *counts.entry(mime_type.clone()).or_insert(0) += 1;
        writer.add_content(ns::CONTENT, rel, title, mime_type, data);
    }

    let host = mirror
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mirror".to_string());
    let real_main = pick_main_page(&html_pages);
    let mut main = real_main.clone();
    if main.as_deref() != Some("index.html") && html_pages.len() > 1 {
        let index_title = opts.title.clone().unwrap_or_else(|| host.clone());
        let index = synthetic_index(&html_pages, &index_title);
        *counts.entry("text/html".to_string()).or_insert(0) += 1;
        writer.add_content(
            ns::CONTENT,
            "index.html",
            index_title,
            "text/html",
            index.into_bytes(),
        );
        main = Some("index.html".to_string());
    }

    if let Some(main) = &main {
        writer.set_main_page(ns::CONTENT, main);
        writer.add_redirect(ns::WELL_KNOWN, "mainPage", "", ns::CONTENT, main);
    }

    let title = opts
        .title
        .clone()
        .or_else(|| {
            real_main
                .as_deref()
                .and_then(|main| html_pages.iter().find(|(path, _)| path == main))
                .map(|(_, title)| title.clone())
                .filter(|title| !title.is_empty())
        })
        .unwrap_or_else(|| host.clone());
    writer.add_metadata("Title", &title);
    writer.add_metadata("Name", &host);
    writer.add_metadata("Language", &opts.language);
    writer.add_metadata(
        "Description",
        opts.description
            .clone()
            .unwrap_or_else(|| format!("Offline mirror of {host}, cloned by ferret.")),
    );
    writer.add_metadata("Creator", "ferret");
    writer.add_metadata("Publisher", "ferret");
    if !opts.date.is_empty() {
        writer.add_metadata("Date", &opts.date);
    }
    writer.add_metadata("Source", &host);
    writer.add_metadata("Scraper", &opts.scraper_version);
    writer.add_metadata("Counter", counter(&counts));
    if let Some(favicon) = crate::icon::favicon48(mirror) {
        writer.add_metadata_bytes("Illustrator_48x48@1", "image/png", favicon);
    }

    let stats = PackStats {
        entries: writer.len(),
        bytes: 0,
        mime_counts: counts,
        clusters_reused: 0,
        clusters_compressed: 0,
        indexed_pages: 0,
    };
    Ok((writer, stats))
}

fn pick_main_page(pages: &[(String, String)]) -> Option<String> {
    if pages.iter().any(|(path, _)| path == "index.html") {
        return Some("index.html".to_string());
    }
    pages
        .iter()
        .min_by(|(left, _), (right, _)| {
            let left_depth = left.matches('/').count();
            let right_depth = right.matches('/').count();
            left_depth.cmp(&right_depth).then(left.cmp(right))
        })
        .map(|(path, _)| path.clone())
}

fn synthetic_index(pages: &[(String, String)], title: &str) -> String {
    let mut sorted: Vec<&(String, String)> = pages.iter().collect();
    sorted.sort_by(|(left_path, left_title), (right_path, right_title)| {
        let left = if left_title.is_empty() {
            left_path
        } else {
            left_title
        };
        let right = if right_title.is_empty() {
            right_path
        } else {
            right_title
        };
        left.to_lowercase()
            .cmp(&right.to_lowercase())
            .then(left_path.cmp(right_path))
    });

    let visible = sorted.len().min(SYNTHETIC_INDEX_LIMIT);
    let mut out = String::new();
    out.push_str("<!doctype html>\n<html><head><meta charset=\"utf-8\">");
    out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">");
    out.push_str("<title>");
    out.push_str(&escape(title));
    out.push_str("</title>");
    out.push_str(
        "<style>body{font-family:system-ui,sans-serif;margin:1.5rem;line-height:1.5}\
         h1{font-size:1.25rem}ul{padding-left:1.25rem}a{color:#06c}</style>",
    );
    out.push_str("</head><body>");
    out.push_str(
        "<!-- generated by ferret: directory index for a mirror with no root index.html -->",
    );
    out.push_str("<h1>");
    out.push_str(&escape(title));
    out.push_str("</h1><ul>\n");
    for (path, page_title) in sorted.iter().take(visible) {
        if path == "index.html" {
            continue;
        }
        out.push_str("<li><a href=\"");
        out.push_str(&escape(path));
        out.push_str("\">");
        out.push_str(&escape(if page_title.is_empty() {
            path
        } else {
            page_title
        }));
        out.push_str("</a></li>\n");
    }
    out.push_str("</ul>");
    if sorted.len() > visible {
        out.push_str(&format!(
            "<p>And {} more pages.</p>",
            sorted.len() - visible
        ));
    }
    out.push_str("</body></html>\n");
    out
}

pub(crate) fn html_title(data: &[u8]) -> String {
    let text = String::from_utf8_lossy(data);
    let document = Html::parse_document(&text);
    let selector = Selector::parse("title").expect("title is a valid selector");
    document
        .select(&selector)
        .next()
        .map(|title| {
            title
                .text()
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

fn counter(counts: &BTreeMap<String, usize>) -> String {
    counts
        .iter()
        .map(|(mime, count)| format!("{mime}={count}"))
        .collect::<Vec<_>>()
        .join(";")
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn write_atomic(out: &Path, bytes: &[u8]) -> Result<(), PackError> {
    let parent = out.parent().filter(|path| !path.as_os_str().is_empty());
    let parent = parent.unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Err(PackError::Output {
            path: out.to_path_buf(),
            message: "the destination directory does not exist".to_string(),
        });
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|error| PackError::Output {
        path: out.to_path_buf(),
        message: error.to_string(),
    })?;
    temp.write_all(bytes).map_err(|error| PackError::Output {
        path: out.to_path_buf(),
        message: error.to_string(),
    })?;
    temp.as_file()
        .sync_all()
        .map_err(|error| PackError::Output {
            path: out.to_path_buf(),
            message: error.to_string(),
        })?;
    if out.exists() {
        std::fs::remove_file(out).map_err(|error| PackError::Output {
            path: out.to_path_buf(),
            message: error.to_string(),
        })?;
    }
    temp.persist(out).map_err(|error| PackError::Output {
        path: out.to_path_buf(),
        message: error.error.to_string(),
    })?;
    // `NamedTempFile` is created 0600 for safety; an archive is meant to be read by others.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(out, std::fs::Permissions::from_mode(0o644));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_zim::Reader;

    fn mirror() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "ferret-pack-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("docs")).expect("dirs");
        std::fs::write(
            root.join("index.html"),
            b"<!doctype html><title>Home &amp; away</title><h1>home</h1>",
        )
        .expect("index");
        std::fs::write(
            root.join("docs/start.html"),
            b"<!doctype html><title>Start</title><h1>start</h1>",
        )
        .expect("docs");
        std::fs::write(root.join("style.css"), b"body{}").expect("css");
        std::fs::write(root.join("logo.png"), b"\x89PNG").expect("png");
        std::fs::create_dir_all(root.join("_ferret")).expect("reserved");
        std::fs::write(root.join("_ferret/state.json"), b"{}").expect("state");
        root
    }

    fn cleanup(root: &Path) {
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn every_mirror_file_becomes_a_content_entry() {
        let root = mirror();
        let (bytes, stats) = pack_bytes(&root, &PackOptions::default()).expect("pack");
        let reader = Reader::new(ferret_zim::BytesSource::new(bytes)).expect("read");
        let urls: Vec<_> = (0..reader.count())
            .map(|index| reader.entry_at(index).expect("entry").url)
            .collect();
        assert!(urls.contains(&"index.html".to_string()));
        assert!(urls.contains(&"docs/start.html".to_string()));
        assert!(urls.contains(&"style.css".to_string()));
        assert!(urls.contains(&"logo.png".to_string()));
        assert!(!urls.iter().any(|url| url.ends_with("state.json")));
        assert_eq!(stats.entries, 14);
        cleanup(&root);
    }

    #[test]
    fn the_root_index_is_the_main_page() {
        let root = mirror();
        let (bytes, _) = pack_bytes(&root, &PackOptions::default()).expect("pack");
        let reader = Reader::new(ferret_zim::BytesSource::new(bytes)).expect("read");
        assert_eq!(
            reader.main_page_ref(),
            Some((ns::CONTENT, "index.html".to_string()))
        );
        cleanup(&root);
    }

    #[test]
    fn a_mirror_without_one_gets_a_synthetic_index() {
        let root = mirror();
        std::fs::remove_file(root.join("index.html")).expect("remove index");
        std::fs::write(root.join("about.html"), b"<title>About</title>").expect("about");
        let (bytes, _) = pack_bytes(&root, &PackOptions::default()).expect("pack");
        let reader = Reader::new(ferret_zim::BytesSource::new(bytes)).expect("read");
        assert_eq!(
            reader.main_page_ref(),
            Some((ns::CONTENT, "index.html".to_string()))
        );
        let index = reader.get(ns::CONTENT, "index.html").expect("synthetic");
        let text = String::from_utf8_lossy(&index.data);
        assert!(text.contains("docs/start.html"));
        assert!(text.contains("Start"));
        assert!(text.contains("about.html"));
        assert!(text.contains("About"));
        cleanup(&root);
    }

    #[test]
    fn the_mandatory_metadata_is_present() {
        let root = mirror();
        let (bytes, _) = pack_bytes(&root, &PackOptions::default()).expect("pack");
        let reader = Reader::new(ferret_zim::BytesSource::new(bytes)).expect("read");
        for key in [
            "Title",
            "Name",
            "Language",
            "Description",
            "Creator",
            "Publisher",
            "Source",
            "Scraper",
            "Counter",
        ] {
            assert!(
                reader.get(ns::METADATA, key).is_ok(),
                "metadata {key} is missing"
            );
        }
        assert_eq!(
            reader.get(ns::METADATA, "Title").expect("title").data,
            b"Home & away"
        );
        cleanup(&root);
    }

    #[test]
    fn an_indexed_pack_carries_a_searchable_private_index() {
        let root = mirror();
        let options = PackOptions {
            index: true,
            ..PackOptions::default()
        };
        let (bytes, stats) = pack_bytes(&root, &options).expect("pack");
        assert!(stats.indexed_pages >= 1);
        let reader = Reader::new(ferret_zim::BytesSource::new(bytes)).expect("read");
        let blob = reader
            .get(ns::SEARCH, crate::index::ENTRY_PATH)
            .expect("index entry");
        let handle = crate::index::open(&blob.data).expect("open index");
        let hits = handle.search("home", 5).expect("search");
        assert!(!hits.is_empty());
        cleanup(&root);
    }

    #[test]
    fn an_incremental_pack_reuses_compressed_clusters() {
        let root = mirror();
        let out = std::env::temp_dir().join(format!(
            "ferret-incremental-{}-{}.zim",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let options = PackOptions {
            out: Some(out.clone()),
            incremental: true,
            ..PackOptions::default()
        };
        let first = pack(&root, &options).expect("first");
        assert!(first.stats.clusters_compressed > 0, "{:?}", first.stats);
        let first_bytes = std::fs::read(&out).expect("first bytes");
        let second = pack(&root, &options).expect("second");
        assert_eq!(second.stats.clusters_compressed, 0, "{:?}", second.stats);
        assert_eq!(
            second.stats.clusters_reused,
            first.stats.clusters_compressed
        );
        assert_eq!(std::fs::read(&out).expect("second bytes"), first_bytes);
        assert!(PathBuf::from(format!("{}.ferretcache", out.display())).is_file());
        let _ = std::fs::remove_file(out);
        let _ = std::fs::remove_file(format!("{}.ferretcache", first.path.display()));
        cleanup(&root);
    }

    #[test]
    fn a_favicon_becomes_the_archive_icon() {
        let root = mirror();
        let image = image::RgbaImage::from_pixel(96, 48, image::Rgba([1, 2, 3, 255]));
        image.save(root.join("apple-touch-icon.png")).expect("icon");
        let (bytes, _) = pack_bytes(&root, &PackOptions::default()).expect("pack");
        let reader = Reader::new(ferret_zim::BytesSource::new(bytes)).expect("read");
        let icon = reader
            .get(ns::METADATA, "Illustrator_48x48@1")
            .expect("icon metadata");
        assert_eq!(icon.mime_type, "image/png");
        let decoded = image::load_from_memory(&icon.data).expect("png");
        assert_eq!((decoded.width(), decoded.height()), (48, 48));
        cleanup(&root);
    }

    #[test]
    fn packing_is_deterministic() {
        let root = mirror();
        let first = pack_bytes(&root, &PackOptions::default()).expect("first").0;
        let second = pack_bytes(&root, &PackOptions::default())
            .expect("second")
            .0;
        assert_eq!(first, second);
        cleanup(&root);
    }

    #[test]
    fn a_bare_host_finds_its_mirror() {
        let root = mirror();
        let parent = root.parent().expect("parent");
        let resolved = resolve_mirror(
            root.file_name().expect("name").to_str().expect("utf8"),
            parent,
        )
        .expect("resolve");
        assert_eq!(resolved, root);
        cleanup(&root);
    }

    #[test]
    fn a_file_is_not_a_mirror() {
        let path = std::env::temp_dir().join(format!("ferret-not-a-mirror-{}", std::process::id()));
        std::fs::write(&path, b"x").expect("write");
        assert!(matches!(
            resolve_mirror(path.to_str().expect("utf8"), Path::new(".")),
            Err(PackError::NotADirectory(_))
        ));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn synthetic_index_is_escaped_and_capped() {
        let pages: Vec<(String, String)> = (0..600)
            .map(|index| (format!("p{index}.html"), format!("<title {index}>")))
            .collect();
        let index = synthetic_index(&pages, "A & B");
        assert!(index.contains("A &amp; B"));
        assert!(index.contains("&lt;title 0&gt;"));
        assert!(index.contains("And 100 more pages."));
    }
}
