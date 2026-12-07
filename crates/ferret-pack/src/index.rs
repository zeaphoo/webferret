//! A private Tantivy full-text index for `ferret open`.
//!
//! This is **route C**: a webferret-owned index, not the ZIM `X/fulltext/xapian` standard index. Kiwix
//! does not read it, and `ferret pack` does not claim Kiwix in-reader search. The index is a zip of a
//! Tantivy directory stored as `X/ferret/tantivy`; `ferret open` extracts it to a temporary directory
//! and answers `/search?q=...`.

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path};

use serde_json::Value;
use tantivy::collector::TopDocs;
use tantivy::query::QueryParser;
use tantivy::schema::{Field, STORED, Schema, TEXT};
use tantivy::{Document, Index, IndexReader, TantivyDocument, doc};
use tempfile::TempDir;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::mime;
use crate::pack;

/// The `X` namespace path.
pub const ENTRY_PATH: &str = "ferret/tantivy";
/// The entry's MIME type. It is a zip of the Tantivy directory.
pub const ENTRY_MIME: &str = "application/zip";

/// A built index ready to be added to an archive.
#[derive(Debug)]
pub struct BuiltIndex {
    /// The zip bytes.
    pub zip: Vec<u8>,
    /// Number of HTML documents indexed.
    pub pages: usize,
}

/// Why an index could not be built, read or queried.
#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    /// A file could not be read or written.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    /// Tantivy refused the schema, index or query.
    #[error("tantivy: {0}")]
    Tantivy(#[from] tantivy::TantivyError),
    /// Tantivy's query parser refused the text.
    #[error("query: {0}")]
    Query(#[from] tantivy::query::QueryParserError),
    /// The zip container is invalid.
    #[error("index zip: {0}")]
    Zip(#[from] zip::result::ZipError),
    /// A zip entry tried to escape the extraction directory.
    #[error("index zip contains an unsafe path")]
    UnsafeEntry,
}

/// One search result.
#[derive(Debug, Clone)]
pub struct SearchHit {
    /// The mirror-relative page path.
    pub path: String,
    /// The page title.
    pub title: String,
    /// Tantivy's score.
    pub score: f32,
}

/// An index extracted from an archive, ready to query.
pub struct IndexHandle {
    _temp: TempDir,
    index: Index,
    schema: Schema,
    reader: IndexReader,
    title: Field,
    body: Field,
}

impl std::fmt::Debug for IndexHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IndexHandle").finish_non_exhaustive()
    }
}

/// Build an index from every HTML page in `mirror`. Returns `None` when the mirror has no HTML.
pub fn build(mirror: &Path) -> Result<Option<BuiltIndex>, IndexError> {
    let temp = TempDir::new()?;
    let mut schema_builder = Schema::builder();
    let path_field = schema_builder.add_text_field("path", STORED);
    let title_field = schema_builder.add_text_field("title", TEXT | STORED);
    let body_field = schema_builder.add_text_field("body", TEXT);
    let schema = schema_builder.build();
    let index = Index::create_in_dir(temp.path(), schema.clone())?;
    let mut writer = index.writer(50_000_000)?;

    let mut pages = 0;
    for entry in WalkDir::new(mirror).sort_by_file_name() {
        let entry =
            entry.map_err(|error| IndexError::Io(std::io::Error::other(error.to_string())))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Ok(relative) = path.strip_prefix(mirror) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if mime::for_path(&relative) != "text/html" {
            continue;
        }
        let data = fs::read(path)?;
        let (title, body) = title_and_text(&data);
        if body.trim().is_empty() {
            continue;
        }
        writer.add_document(doc!(
            path_field => relative,
            title_field => title,
            body_field => body,
        ))?;
        pages += 1;
    }

    writer.commit()?;
    writer.wait_merging_threads()?;
    if pages == 0 {
        return Ok(None);
    }

    let zip = zip_directory(temp.path())?;
    Ok(Some(BuiltIndex { zip, pages }))
}

/// Open an index from the zip stored in an archive.
pub fn open(bytes: &[u8]) -> Result<IndexHandle, IndexError> {
    let temp = TempDir::new()?;
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name()?.to_string();
        let path = Path::new(&name);
        if path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err(IndexError::UnsafeEntry);
        }
        let target = temp.path().join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::File::create(&target)?;
        std::io::copy(&mut entry, &mut file)?;
    }

    let index = Index::open_in_dir(temp.path())?;
    let schema = index.schema();
    let title = schema.get_field("title").map_err(|_| {
        IndexError::Tantivy(tantivy::TantivyError::SchemaError(
            "the index has no title field".to_string(),
        ))
    })?;
    let body = schema.get_field("body").map_err(|_| {
        IndexError::Tantivy(tantivy::TantivyError::SchemaError(
            "the index has no body field".to_string(),
        ))
    })?;
    let reader = index.reader()?;
    Ok(IndexHandle {
        _temp: temp,
        index,
        schema,
        reader,
        title,
        body,
    })
}

impl IndexHandle {
    /// Query the index and return up to `limit` hits.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, IndexError> {
        let parser = QueryParser::for_index(&self.index, vec![self.title, self.body]);
        let query = parser.parse_query(query)?;
        let searcher = self.reader.searcher();
        let top = searcher.search(&query, &TopDocs::with_limit(limit.clamp(1, 50)))?;
        let mut hits = Vec::with_capacity(top.len());
        for (score, address) in top {
            let document: TantivyDocument = searcher.doc(address)?;
            let raw = document.to_json(&self.schema);
            let json: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
            hits.push(SearchHit {
                path: json_string(&json, "path"),
                title: json_string(&json, "title"),
                score,
            });
        }
        Ok(hits)
    }
}

fn json_string(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items
            .first()
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

fn title_and_text(data: &[u8]) -> (String, String) {
    let html = String::from_utf8_lossy(data);
    let document = scraper::Html::parse_document(&html);
    let title = pack::html_title(data);
    let selector = scraper::Selector::parse("h1,h2,h3,h4,h5,h6,p,li,td,th,blockquote,pre")
        .expect("a valid selector");
    let text = document
        .select(&selector)
        .flat_map(|element| element.text())
        .collect::<Vec<_>>()
        .join(" ");
    (title, text)
}

fn zip_directory(directory: &Path) -> Result<Vec<u8>, IndexError> {
    let cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(cursor);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for entry in WalkDir::new(directory).sort_by_file_name() {
        let entry =
            entry.map_err(|error| IndexError::Io(std::io::Error::other(error.to_string())))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let relative = path
            .strip_prefix(directory)
            .map_err(|_| IndexError::UnsafeEntry)?
            .to_string_lossy()
            .replace('\\', "/");
        zip.start_file(relative, options)?;
        let mut file = fs::File::open(path)?;
        let mut buffer = Vec::new();
        file.read_to_end(&mut buffer)?;
        zip.write_all(&buffer)?;
    }
    let cursor = zip.finish()?;
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mirror() -> (TempDir, std::path::PathBuf) {
        let temp = TempDir::new().expect("temp");
        let root = temp.path().to_path_buf();
        fs::create_dir_all(root.join("docs")).expect("dirs");
        fs::write(
            root.join("index.html"),
            b"<!doctype html><title>Rust Async</title><h1>Rust Async</h1><p>A runtime for Rust futures.</p>",
        )
        .expect("page");
        fs::write(
            root.join("docs/start.html"),
            b"<!doctype html><title>Tokio</title><p>The Tokio runtime and scheduler.</p>",
        )
        .expect("page");
        (temp, root)
    }

    #[test]
    fn an_index_round_trips_through_zip() {
        let (_temp, root) = mirror();
        let built = build(&root).expect("build").expect("html");
        assert_eq!(built.pages, 2);
        let handle = open(&built.zip).expect("open");
        let hits = handle.search("tokio scheduler", 5).expect("search");
        assert!(!hits.is_empty());
        assert!(hits.iter().any(|hit| hit.path == "docs/start.html"));
    }

    #[test]
    fn a_mirror_without_html_has_no_index() {
        let temp = TempDir::new().expect("temp");
        fs::write(temp.path().join("style.css"), b"body{}").expect("css");
        assert!(build(temp.path()).expect("build").is_none());
    }

    #[test]
    fn an_unsafe_zip_entry_is_refused() {
        let cursor = Cursor::new(Vec::new());
        let mut zip = ZipWriter::new(cursor);
        zip.start_file("../escape", SimpleFileOptions::default())
            .expect("entry");
        zip.write_all(b"x").expect("write");
        let bytes = zip.finish().expect("finish").into_inner();
        assert!(matches!(open(&bytes), Err(IndexError::UnsafeEntry)));
    }
}
