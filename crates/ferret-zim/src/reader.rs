//! Random access to a ZIM archive.
//!
//! The reader needs a random-access source, not a stream: the URL pointer list points at directory
//! entries scattered through the file, and a directory entry points at a cluster. [`Source`] is the
//! one method pair that makes a file and an in-memory fixture interchangeable, and a [`Section`] is
//! what an archive appended to an executable will hand the reader later.
//!
//! Decompressed clusters are cached, because a page and its assets are usually packed into the same
//! cluster and a reader should inflate it once.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::format::{
    COMPRESSION_NONE, COMPRESSION_XZ, COMPRESSION_ZSTD, EXTENDED_FLAG, HEADER_LEN, Header,
    MAJOR_VERSION, MINOR_VERSION, NO_MAIN_PAGE, REDIRECT_ENTRY,
};
use crate::{Error, Result, codec};

/// The most redirects a lookup will follow before declaring a loop.
const MAX_REDIRECT_HOPS: u8 = 16;

/// A decompressed cluster and whether its blob offsets are 64-bit.
type CachedCluster = (Arc<Vec<u8>>, bool);

/// Decompressed clusters by index.
type ClusterCache = Mutex<HashMap<u32, CachedCluster>>;

/// A random-access byte source: a file, a byte slice, or a section of another source.
pub trait Source: Send + Sync {
    /// Read up to `buf.len()` bytes starting at `offset`. Returns the number read, which may be
    /// short only at end of file.
    fn read_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<usize>;

    /// Total length in bytes.
    fn len(&self) -> u64;

    /// Whether the source is empty.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A file opened for random access.
#[derive(Debug)]
pub struct FileSource {
    file: Mutex<File>,
    len: u64,
}

impl FileSource {
    /// Open `path` and record its length.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self {
            file: Mutex::new(file),
            len,
        })
    }
}

impl Source for FileSource {
    fn read_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
        let mut file = self
            .file
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        file.seek(SeekFrom::Start(offset))?;
        let mut read = 0;
        while read < buf.len() {
            let n = file.read(&mut buf[read..])?;
            if n == 0 {
                break;
            }
            read += n;
        }
        Ok(read)
    }

    fn len(&self) -> u64 {
        self.len
    }
}

/// An archive held in memory, for tests and for a small embedded payload.
#[derive(Debug, Clone)]
pub struct BytesSource {
    bytes: Arc<[u8]>,
}

impl BytesSource {
    /// Wrap a byte vector.
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes: Arc::from(bytes),
        }
    }

    /// Wrap a borrowed slice by copying it.
    #[must_use]
    pub fn from_slice(bytes: &[u8]) -> Self {
        Self::new(bytes.to_vec())
    }
}

impl Source for BytesSource {
    fn read_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        if start >= self.bytes.len() {
            return Ok(0);
        }
        let end = self.bytes.len().min(start.saturating_add(buf.len()));
        let n = end - start;
        buf[..n].copy_from_slice(&self.bytes[start..end]);
        Ok(n)
    }

    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
}

impl Source for &[u8] {
    fn read_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let total = <[u8]>::len(self);
        if start >= total {
            return Ok(0);
        }
        let end = total.min(start.saturating_add(buf.len()));
        let n = end - start;
        buf[..n].copy_from_slice(&self[start..end]);
        Ok(n)
    }

    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }
}

/// A bounded view of another source. The future embedded-archive mode uses this to treat the bytes
/// after an executable's trailer as a standalone ZIM file.
#[derive(Debug)]
pub struct Section<S: Source> {
    source: Arc<S>,
    start: u64,
    len: u64,
}

impl<S: Source> Section<S> {
    /// Create a section. Bounds are checked against the inner source.
    pub fn new(source: Arc<S>, start: u64, len: u64) -> Result<Self> {
        let end = start
            .checked_add(len)
            .ok_or(Error::InconsistentHeader("section overflows"))?;
        if end > source.len() {
            return Err(Error::InconsistentHeader("section is outside its source"));
        }
        Ok(Self { source, start, len })
    }
}

impl<S: Source> Source for Section<S> {
    fn read_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
        if offset >= self.len {
            return Ok(0);
        }
        let available = (self.len - offset).min(buf.len() as u64) as usize;
        self.source
            .read_at(&mut buf[..available], self.start + offset)
    }

    fn len(&self) -> u64 {
        self.len
    }
}

/// One directory entry as stored. A redirect keeps `data` empty and names its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Namespace byte.
    pub namespace: u8,
    /// URL within the namespace.
    pub url: String,
    /// Title shown by a reader.
    pub title: String,
    /// MIME type, or empty for a redirect.
    pub mime_type: String,
    /// Whether this entry is a redirect.
    pub redirect: bool,
    /// Target namespace, when this is a redirect.
    pub redirect_namespace: Option<u8>,
    /// Target URL, when this is a redirect.
    pub redirect_url: Option<String>,
    /// Content bytes, empty for a redirect.
    pub data: Vec<u8>,
}

/// A resolved lookup: the entry's bytes and metadata, with redirects followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    /// Namespace of the resolved entry.
    pub namespace: u8,
    /// URL of the resolved entry.
    pub url: String,
    /// Title of the resolved entry.
    pub title: String,
    /// MIME type of the resolved entry.
    pub mime_type: String,
    /// Bytes of the resolved entry.
    pub data: Vec<u8>,
}

/// A read-only archive.
pub struct Reader<S: Source> {
    source: S,
    size: u64,
    header: Header,
    mimes: Vec<String>,
    cache: ClusterCache,
}

impl<S: Source> std::fmt::Debug for Reader<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reader")
            .field("size", &self.size)
            .field("articles", &self.header.article_count)
            .field("clusters", &self.header.cluster_count)
            .field("mimes", &self.mimes)
            .finish()
    }
}

impl Reader<FileSource> {
    /// Open an archive on disk.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::new(FileSource::open(path)?)
    }
}

impl<S: Source> Reader<S> {
    /// Build a reader over `source`, validating the header, version and MIME list.
    pub fn new(source: S) -> Result<Self> {
        let size = source.len();
        if size < HEADER_LEN as u64 {
            return Err(Error::Truncated);
        }

        let header_bytes = read_exact(&source, 0, HEADER_LEN)?;
        let header = Header::parse(&header_bytes)?;
        let major = u16::from_le_bytes([header_bytes[4], header_bytes[5]]);
        let minor = u16::from_le_bytes([header_bytes[6], header_bytes[7]]);
        validate_header(&header, size, major, minor)?;

        let mime_len = (header.url_ptr_pos - header.mime_list_pos) as usize;
        let mime_bytes = read_exact(&source, header.mime_list_pos, mime_len)?;
        let mimes = parse_mimes(&mime_bytes, header.mime_list_pos)?;

        Ok(Self {
            source,
            size,
            header,
            mimes,
            cache: Mutex::new(HashMap::new()),
        })
    }

    /// The decoded header.
    #[must_use]
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Number of directory entries, redirects included.
    #[must_use]
    pub fn count(&self) -> u32 {
        self.header.article_count
    }

    /// The archive's MIME-type list.
    #[must_use]
    pub fn mime_types(&self) -> &[String] {
        &self.mimes
    }

    /// The main page's namespace and URL, when one is set.
    #[must_use]
    pub fn main_page_ref(&self) -> Option<(u8, String)> {
        if self.header.main_page == NO_MAIN_PAGE {
            return None;
        }
        let dirent = self.dirent_at(self.header.main_page).ok()?;
        Some((dirent.namespace, dirent.url))
    }

    /// The main page's bytes, following redirects.
    pub fn main_page(&self) -> Result<Blob> {
        if self.header.main_page == NO_MAIN_PAGE {
            return Err(Error::InconsistentHeader("the archive has no main page"));
        }
        self.blob_at(self.header.main_page, 0)
    }

    /// Read the directory entry at `index` exactly as stored. Redirects are not followed.
    pub fn entry_at(&self, index: u32) -> Result<Entry> {
        let dirent = self.dirent_at(index)?;
        let mime_type = self.mime_of(dirent.mime_idx).unwrap_or_default();
        if dirent.redirect {
            let target = self.dirent_at(dirent.target_index)?;
            return Ok(Entry {
                namespace: dirent.namespace,
                url: dirent.url,
                title: dirent.title,
                mime_type,
                redirect: true,
                redirect_namespace: Some(target.namespace),
                redirect_url: Some(target.url),
                data: Vec::new(),
            });
        }

        Ok(Entry {
            namespace: dirent.namespace,
            url: dirent.url,
            title: dirent.title,
            mime_type,
            redirect: false,
            redirect_namespace: None,
            redirect_url: None,
            data: self.blob_data(dirent.cluster, dirent.blob)?,
        })
    }

    /// Resolve `(namespace, url)`, following redirects.
    pub fn get(&self, namespace: u8, url: &str) -> Result<Blob> {
        let target = key(namespace, url);
        let mut low = 0u32;
        let mut high = self.header.article_count;
        while low < high {
            let middle = low + (high - low) / 2;
            let dirent = self.dirent_at(middle)?;
            match key(dirent.namespace, &dirent.url).cmp(&target) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => return self.blob_at(middle, 0),
            }
        }
        Err(Error::NotFound {
            namespace: namespace as char,
            url: url.to_string(),
        })
    }

    /// The compression code of a cluster, for tests and diagnostics.
    #[cfg(test)]
    pub(crate) fn cluster_compression_for_test(&self, cluster: u32) -> Result<u8> {
        let start = self.cluster_offset(cluster)?;
        let info = read_exact(&self.source, start, 1)?;
        Ok(info[0] & 0x0f)
    }

    fn blob_at(&self, index: u32, hop: u8) -> Result<Blob> {
        if hop > MAX_REDIRECT_HOPS {
            let dirent = self.dirent_at(index)?;
            return Err(Error::RedirectLoop {
                key: display_key(dirent.namespace, &dirent.url),
            });
        }
        let dirent = self.dirent_at(index)?;
        if dirent.redirect {
            return self.blob_at(dirent.target_index, hop + 1);
        }
        let data = self.blob_data(dirent.cluster, dirent.blob)?;
        let mime_type = self.mime_of(dirent.mime_idx).unwrap_or_default();
        Ok(Blob {
            namespace: dirent.namespace,
            url: dirent.url,
            title: dirent.title,
            mime_type,
            data,
        })
    }

    fn dirent_at(&self, index: u32) -> Result<Dirent> {
        if index >= self.header.article_count {
            return Err(Error::EntryOutOfRange(index));
        }
        let pointer_at = self
            .header
            .url_ptr_pos
            .checked_add(8 * u64::from(index))
            .ok_or(Error::InconsistentHeader("URL pointer position overflows"))?;
        let pointer = self.read_u64(pointer_at)?;

        let mut window = 512usize;
        loop {
            let buffer = self.read_up_to(pointer, window)?;
            if buffer.len() < 12 {
                return Err(Error::Truncated);
            }

            let mime_idx = u16::from_le_bytes([buffer[0], buffer[1]]);
            let namespace = buffer[3];
            let head_len;
            let mut redirect = false;
            let mut cluster = 0;
            let mut blob = 0;
            let mut target_index = 0;

            if mime_idx == REDIRECT_ENTRY {
                if buffer.len() < 12 {
                    return Err(Error::Truncated);
                }
                redirect = true;
                target_index = u32::from_le_bytes(buffer[8..12].try_into().expect("four bytes"));
                head_len = 12;
            } else {
                if buffer.len() < 16 {
                    return Err(Error::Truncated);
                }
                cluster = u32::from_le_bytes(buffer[8..12].try_into().expect("four bytes"));
                blob = u32::from_le_bytes(buffer[12..16].try_into().expect("four bytes"));
                head_len = 16;
            }

            let Some((url, after_url)) = read_cstring(&buffer, head_len) else {
                if self.can_grow(pointer, window) {
                    window *= 4;
                    continue;
                }
                return Err(Error::UnterminatedString(pointer));
            };
            let Some((title, _)) = read_cstring(&buffer, after_url) else {
                if self.can_grow(pointer, window) {
                    window *= 4;
                    continue;
                }
                return Err(Error::UnterminatedString(pointer));
            };

            return Ok(Dirent {
                namespace,
                url,
                title,
                mime_idx,
                cluster,
                blob,
                redirect,
                target_index,
            });
        }
    }

    fn can_grow(&self, pointer: u64, window: usize) -> bool {
        window < (1 << 20) && pointer.saturating_add(window as u64) < self.size
    }

    fn mime_of(&self, index: u16) -> Option<String> {
        self.mimes.get(index as usize).cloned()
    }

    fn blob_data(&self, cluster: u32, blob: u32) -> Result<Vec<u8>> {
        let (data, extended) = self.cluster_data(cluster)?;
        let width = if extended { 8usize } else { 4usize };
        let blob = blob as usize;
        let need = (blob + 2)
            .checked_mul(width)
            .ok_or(Error::BadBlobOffsets(cluster))?;
        if need > data.len() {
            return Err(Error::BadBlobOffsets(cluster));
        }

        let start = read_offset(&data[blob * width..], width);
        let end = read_offset(&data[(blob + 1) * width..], width);
        if start > end || end > data.len() as u64 {
            return Err(Error::BadBlobOffsets(cluster));
        }
        Ok(data[start as usize..end as usize].to_vec())
    }

    fn cluster_data(&self, cluster: u32) -> Result<(Arc<Vec<u8>>, bool)> {
        if let Some((data, extended)) = self
            .cache
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(&cluster)
            .cloned()
        {
            return Ok((data, extended));
        }

        let start = self.cluster_offset(cluster)?;
        let end = if cluster + 1 < self.header.cluster_count {
            self.cluster_offset(cluster + 1)?
        } else {
            self.header.checksum_pos
        };
        if start >= end || end > self.size {
            return Err(Error::ClusterOutOfBounds(cluster));
        }

        let raw_len =
            usize::try_from(end - start).map_err(|_| Error::ClusterOutOfBounds(cluster))?;
        let raw = read_exact(&self.source, start, raw_len)?;
        let Some((&info, body)) = raw.split_first() else {
            return Err(Error::ClusterOutOfBounds(cluster));
        };
        let compression = info & 0x0f;
        let extended = info & EXTENDED_FLAG != 0;
        let data = match compression {
            COMPRESSION_NONE => body.to_vec(),
            COMPRESSION_ZSTD => codec::decode(body)
                .map_err(|error| Error::BadCompression(cluster, error.to_string()))?,
            COMPRESSION_XZ => {
                return Err(Error::UnsupportedCompression {
                    cluster,
                    compression,
                });
            }
            other => {
                return Err(Error::UnsupportedCompression {
                    cluster,
                    compression: other,
                });
            }
        };

        let data = Arc::new(data);
        self.cache
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(cluster, (Arc::clone(&data), extended));
        Ok((data, extended))
    }

    fn cluster_offset(&self, cluster: u32) -> Result<u64> {
        let at = self
            .header
            .cluster_ptr_pos
            .checked_add(8 * u64::from(cluster))
            .ok_or(Error::InconsistentHeader(
                "cluster pointer position overflows",
            ))?;
        self.read_u64(at)
    }

    fn read_u64(&self, offset: u64) -> Result<u64> {
        let bytes = read_exact(&self.source, offset, 8)?;
        Ok(u64::from_le_bytes(bytes.try_into().expect("eight bytes")))
    }

    fn read_up_to(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        if offset >= self.size {
            return Ok(Vec::new());
        }
        let want = usize::try_from((self.size - offset).min(len as u64)).unwrap_or(len);
        let mut buffer = vec![0u8; want];
        let mut read = 0;
        while read < want {
            let n = self
                .source
                .read_at(&mut buffer[read..], offset + read as u64)?;
            if n == 0 {
                break;
            }
            read += n;
        }
        buffer.truncate(read);
        Ok(buffer)
    }
}

#[derive(Debug)]
struct Dirent {
    namespace: u8,
    url: String,
    title: String,
    mime_idx: u16,
    cluster: u32,
    blob: u32,
    redirect: bool,
    target_index: u32,
}

fn validate_header(header: &Header, size: u64, major: u16, minor: u16) -> Result<()> {
    // The reader is deliberately strict about the version: a minor-version-0 archive uses the old
    // multi-namespace URL scheme, and reading it as if it were version 1 would return the wrong keys.
    if major != MAJOR_VERSION || minor > MINOR_VERSION {
        return Err(Error::UnsupportedVersion { major, minor });
    }

    let last_pointer = header
        .url_ptr_pos
        .max(header.title_ptr_pos)
        .max(header.cluster_ptr_pos);
    if header.mime_list_pos > header.url_ptr_pos
        || header.url_ptr_pos > header.title_ptr_pos
        || header.title_ptr_pos > header.cluster_ptr_pos
        || header.cluster_ptr_pos > header.checksum_pos
        || last_pointer > size
    {
        return Err(Error::InconsistentHeader(
            "offsets are out of order or outside the file",
        ));
    }
    let end = header
        .checksum_pos
        .checked_add(16)
        .ok_or(Error::InconsistentHeader("checksum position overflows"))?;
    if end > size {
        return Err(Error::Truncated);
    }
    let url_table_end = header
        .url_ptr_pos
        .checked_add(8 * u64::from(header.article_count))
        .ok_or(Error::InconsistentHeader("URL pointer table overflows"))?;
    let title_table_end = header
        .title_ptr_pos
        .checked_add(4 * u64::from(header.article_count))
        .ok_or(Error::InconsistentHeader("title pointer table overflows"))?;
    let cluster_table_end = header
        .cluster_ptr_pos
        .checked_add(8 * u64::from(header.cluster_count))
        .ok_or(Error::InconsistentHeader("cluster pointer table overflows"))?;
    if url_table_end > header.checksum_pos
        || title_table_end > header.checksum_pos
        || cluster_table_end > header.checksum_pos
    {
        return Err(Error::InconsistentHeader(
            "a pointer table runs past the checksum",
        ));
    }
    Ok(())
}

fn parse_mimes(bytes: &[u8], base: u64) -> Result<Vec<String>> {
    let mut mimes = Vec::new();
    let mut start = 0usize;
    loop {
        if start >= bytes.len() {
            return Err(Error::UnterminatedString(base + start as u64));
        }
        let Some(end) = bytes[start..].iter().position(|byte| *byte == 0) else {
            return Err(Error::UnterminatedString(base + start as u64));
        };
        if end == 0 {
            break;
        }
        mimes.push(String::from_utf8_lossy(&bytes[start..start + end]).into_owned());
        start += end + 1;
    }
    Ok(mimes)
}

fn key(namespace: u8, url: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(1 + url.len());
    key.push(namespace);
    key.extend_from_slice(url.as_bytes());
    key
}

fn display_key(namespace: u8, url: &str) -> String {
    format!("{}/{url}", namespace as char)
}

fn read_cstring(buffer: &[u8], start: usize) -> Option<(String, usize)> {
    let rest = buffer.get(start..)?;
    let end = rest.iter().position(|byte| *byte == 0)?;
    Some((
        String::from_utf8_lossy(&rest[..end]).into_owned(),
        start + end + 1,
    ))
}

fn read_exact<S: Source>(source: &S, offset: u64, len: usize) -> Result<Vec<u8>> {
    let mut buffer = vec![0u8; len];
    let mut read = 0;
    while read < len {
        let n = source.read_at(&mut buffer[read..], offset + read as u64)?;
        if n == 0 {
            return Err(Error::Truncated);
        }
        read += n;
    }
    Ok(buffer)
}

fn read_offset(bytes: &[u8], width: usize) -> u64 {
    if width == 8 {
        u64::from_le_bytes(bytes[..8].try_into().expect("eight bytes"))
    } else {
        u64::from(u32::from_le_bytes(
            bytes[..4].try_into().expect("four bytes"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Writer, ns};

    fn archive() -> BytesSource {
        let mut writer = Writer::new();
        writer.add_content(
            ns::CONTENT,
            "index.html",
            "Home",
            "text/html",
            b"<h1>home</h1>".to_vec(),
        );
        writer.add_content(ns::CONTENT, "style.css", "", "text/css", b"body{}".to_vec());
        writer.add_content(
            ns::CONTENT,
            "logo.png",
            "",
            "image/png",
            b"\x89PNG".to_vec(),
        );
        writer.add_redirect(ns::WELL_KNOWN, "mainPage", "", ns::CONTENT, "index.html");
        writer.set_main_page(ns::CONTENT, "index.html");
        writer.add_metadata("Title", "fixture");
        BytesSource::new(writer.to_bytes().expect("write"))
    }

    #[test]
    fn every_written_entry_reads_back() {
        let reader = Reader::new(archive()).expect("read");
        assert_eq!(reader.count(), 5);
        assert_eq!(
            reader.get(ns::CONTENT, "index.html").expect("entry").data,
            b"<h1>home</h1>"
        );
        assert_eq!(
            reader.get(ns::CONTENT, "style.css").expect("entry").data,
            b"body{}"
        );
        assert_eq!(
            reader.get(ns::CONTENT, "logo.png").expect("entry").data,
            b"\x89PNG"
        );
    }

    #[test]
    fn a_redirect_resolves_to_its_target() {
        let reader = Reader::new(archive()).expect("read");
        let blob = reader.get(ns::WELL_KNOWN, "mainPage").expect("redirect");
        assert_eq!(blob.namespace, ns::CONTENT);
        assert_eq!(blob.url, "index.html");
        assert_eq!(blob.data, b"<h1>home</h1>");
    }

    #[test]
    fn the_main_page_is_recorded() {
        let reader = Reader::new(archive()).expect("read");
        assert_eq!(
            reader.main_page_ref(),
            Some((ns::CONTENT, "index.html".to_string()))
        );
        assert_eq!(reader.main_page().expect("main").data, b"<h1>home</h1>");
    }

    #[test]
    fn an_unknown_entry_is_a_named_error() {
        let reader = Reader::new(archive()).expect("read");
        assert!(matches!(
            reader.get(ns::CONTENT, "missing"),
            Err(Error::NotFound { .. })
        ));
    }

    #[test]
    fn iteration_preserves_redirect_entries() {
        let reader = Reader::new(archive()).expect("read");
        let entries: Vec<_> = (0..reader.count())
            .map(|index| reader.entry_at(index).expect("entry"))
            .collect();
        assert!(entries.iter().any(|entry| entry.redirect));
    }

    #[test]
    fn the_mime_list_reads_back() {
        let reader = Reader::new(archive()).expect("read");
        assert_eq!(
            reader.mime_types(),
            &[
                "text/html".to_string(),
                "image/png".into(),
                "text/css".into(),
                "text/plain".into()
            ]
        );
    }

    #[test]
    fn a_long_url_is_read() {
        let mut writer = Writer::new();
        let long = format!("docs/{}", "a".repeat(2000));
        writer.add_content(ns::CONTENT, long.clone(), "", "text/html", b"x".to_vec());
        let reader =
            Reader::new(BytesSource::new(writer.to_bytes().expect("write"))).expect("read");
        assert_eq!(reader.entry_at(0).expect("entry").url, long);
    }

    #[test]
    fn a_redirect_loop_is_refused() {
        let mut writer = Writer::new();
        writer.add_redirect(ns::CONTENT, "a", "", ns::CONTENT, "b");
        writer.add_redirect(ns::CONTENT, "b", "", ns::CONTENT, "a");
        let reader =
            Reader::new(BytesSource::new(writer.to_bytes().expect("write"))).expect("read");
        assert!(matches!(
            reader.get(ns::CONTENT, "a"),
            Err(Error::RedirectLoop { .. })
        ));
    }

    #[test]
    fn a_bad_magic_is_rejected() {
        let mut bytes = archive().read_at_vec();
        bytes[0] = 0;
        assert!(matches!(
            Reader::new(BytesSource::new(bytes)),
            Err(Error::BadMagic)
        ));
    }

    #[test]
    fn a_truncated_file_is_rejected() {
        let bytes = archive().read_at_vec();
        assert!(matches!(
            Reader::new(BytesSource::new(bytes[..HEADER_LEN / 2].to_vec())),
            Err(Error::Truncated)
        ));
    }

    trait ReadAtVec {
        fn read_at_vec(&self) -> Vec<u8>;
    }

    impl ReadAtVec for BytesSource {
        fn read_at_vec(&self) -> Vec<u8> {
            let mut out = vec![0u8; self.len() as usize];
            self.read_at(&mut out, 0).expect("read");
            out
        }
    }
}
