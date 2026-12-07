//! The archive writer.
//!
//! The writer holds entries in memory, computes the entire layout, then emits it in the format's
//! fixed order. That two-pass shape is what makes every cross-reference an absolute position without
//! seeking or patching: positions are known before the first byte is written.
//!
//! Entries are sorted by `namespace || url` (byte order). The MIME list follows first-seen order over
//! that sort, title pointers sort by `namespace || title`, and the UUID hashes the entries in URL
//! order. Given the same entries and metadata, the output is byte-identical.

use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

use md5::{Digest, Md5};

use crate::codec;
use crate::format::{
    COMPRESSION_NONE, COMPRESSION_ZSTD, HEADER_LEN, Header, NO_MAIN_PAGE, REDIRECT_ENTRY, ns,
};
use crate::{Error, Result};

/// Cluster size target. A cluster is closed once it reaches this size; a single blob larger than it
/// is allowed to exceed it, because splitting a blob is not an option the format offers.
const MAX_CLUSTER_CONTENT: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
struct Entry {
    namespace: u8,
    url: String,
    title: String,
    mime: String,
    data: Vec<u8>,
    redirect: Option<(u8, String)>,
}

impl Entry {
    fn key(&self) -> Vec<u8> {
        key(self.namespace, &self.url)
    }

    fn display_key(&self) -> String {
        display_key(self.namespace, &self.url)
    }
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

/// Builds a ZIM archive.
///
/// ```
/// use ferret_zim::{Writer, ns};
///
/// let mut writer = Writer::new();
/// writer.add_content(ns::CONTENT, "index.html", "Home", "text/html", b"<h1>hi</h1>".to_vec());
/// writer.set_main_page(ns::CONTENT, "index.html");
/// let bytes = writer.to_bytes().expect("an in-memory archive writes");
/// assert!(bytes.starts_with(&ferret_zim::MAGIC.to_le_bytes()));
/// ```
pub type Compressor = dyn Fn(&[u8]) -> Result<Vec<u8>> + Send + Sync;

/// Builds a ZIM archive.
#[derive(Default)]
pub struct Writer {
    entries: Vec<Entry>,
    index: HashMap<Vec<u8>, usize>,
    main_key: Option<Vec<u8>>,
    no_compress: bool,
    compress: Option<Arc<Compressor>>,
}

impl std::fmt::Debug for Writer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Writer")
            .field("entries", &self.entries.len())
            .field("no_compress", &self.no_compress)
            .field("custom_compress", &self.compress.is_some())
            .finish()
    }
}

impl Writer {
    /// An empty writer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Store every cluster raw. Useful when the input is already compressed, or when a reader
    /// without zstd must open the file.
    pub fn set_no_compress(&mut self, no_compress: bool) {
        self.no_compress = no_compress;
    }

    /// Replace the zstd compressor. The function must return zstd-compressed bytes; a caching
    /// wrapper can reuse an unchanged cluster's bytes while still producing a valid archive.
    pub fn set_compress<F>(&mut self, compress: F)
    where
        F: Fn(&[u8]) -> Result<Vec<u8>> + Send + Sync + 'static,
    {
        self.compress = Some(Arc::new(compress));
    }

    /// Number of entries, redirects included.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no entry has been added.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Add a content entry. A later add with the same `(namespace, url)` replaces the earlier one in
    /// place, keeping its position in insertion order. An empty title falls back to the URL, and an
    /// empty MIME type to `application/octet-stream`.
    pub fn add_content(
        &mut self,
        namespace: u8,
        url: impl Into<String>,
        title: impl Into<String>,
        mime: impl Into<String>,
        data: Vec<u8>,
    ) {
        let url = url.into();
        let mut title = title.into();
        if title.is_empty() {
            title.clone_from(&url);
        }
        let mut mime = mime.into();
        if mime.is_empty() {
            mime.push_str("application/octet-stream");
        }
        self.put(Entry {
            namespace,
            url,
            title,
            mime,
            data,
            redirect: None,
        });
    }

    /// Add a text entry in the `M` namespace, such as `Title` or `Language`.
    pub fn add_metadata(&mut self, name: impl Into<String>, value: impl AsRef<str>) {
        self.add_content(
            ns::METADATA,
            name,
            "",
            "text/plain",
            value.as_ref().as_bytes().to_vec(),
        );
    }

    /// Add a binary entry in the `M` namespace, such as an icon.
    pub fn add_metadata_bytes(
        &mut self,
        name: impl Into<String>,
        mime: impl Into<String>,
        data: Vec<u8>,
    ) {
        self.add_content(ns::METADATA, name, "", mime, data);
    }

    /// Add a redirect. The target is resolved during planning; a missing target is an error.
    pub fn add_redirect(
        &mut self,
        namespace: u8,
        url: impl Into<String>,
        title: impl Into<String>,
        target_namespace: u8,
        target_url: impl Into<String>,
    ) {
        let url = url.into();
        let mut title = title.into();
        if title.is_empty() {
            title.clone_from(&url);
        }
        self.put(Entry {
            namespace,
            url,
            title,
            mime: String::new(),
            data: Vec::new(),
            redirect: Some((target_namespace, target_url.into())),
        });
    }

    /// Mark an existing entry as the archive's main page.
    pub fn set_main_page(&mut self, namespace: u8, url: impl AsRef<str>) {
        self.main_key = Some(key(namespace, url.as_ref()));
    }

    /// Serialise the archive to `out`. Returns the number of bytes written, checksum included.
    pub fn write_to<W: Write>(&self, out: &mut W) -> Result<u64> {
        let plan = self.plan()?;
        let mut hasher = Md5::new();
        let mut total = 0u64;

        let mut sections: Vec<&[u8]> =
            Vec::with_capacity(5 + plan.dirents.len() + plan.clusters.len());
        sections.push(&plan.header);
        sections.push(&plan.mime_list);
        sections.push(&plan.url_ptrs);
        sections.push(&plan.title_ptrs);
        sections.push(&plan.cluster_ptrs);
        for dirent in &plan.dirents {
            sections.push(dirent);
        }
        for cluster in &plan.clusters {
            sections.push(cluster);
        }

        for section in sections {
            hasher.update(section);
            out.write_all(section)?;
            total += section.len() as u64;
        }

        let digest = hasher.finalize();
        out.write_all(&digest)?;
        total += digest.len() as u64;
        Ok(total)
    }

    /// Serialise the archive into a byte vector.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.write_to(&mut out)?;
        Ok(out)
    }

    fn put(&mut self, entry: Entry) {
        let key = entry.key();
        if let Some(&at) = self.index.get(&key) {
            self.entries[at] = entry;
            return;
        }
        self.index.insert(key, self.entries.len());
        self.entries.push(entry);
    }

    fn plan(&self) -> Result<Plan> {
        let mut entries: Vec<&Entry> = self.entries.iter().collect();
        entries.sort_by(|a, b| (a.namespace, a.url.as_str()).cmp(&(b.namespace, b.url.as_str())));

        let mut by_key: HashMap<Vec<u8>, u32> = HashMap::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            by_key.insert(entry.key(), index as u32);
        }

        let mut assigned: Vec<Assigned> = vec![Assigned::default(); entries.len()];
        for (index, entry) in entries.iter().enumerate() {
            if let Some((target_namespace, target_url)) = &entry.redirect {
                let target_key = key(*target_namespace, target_url);
                let Some(&target) = by_key.get(&target_key) else {
                    return Err(Error::MissingRedirectTarget {
                        from: entry.display_key(),
                        to: display_key(*target_namespace, target_url),
                    });
                };
                assigned[index].target_index = target;
            }
        }

        let (mime_list, mime_indexes) = Self::build_mime_list(&entries);
        for (index, entry) in entries.iter().enumerate() {
            if entry.redirect.is_none() {
                assigned[index].mime_idx = mime_indexes[&entry.mime];
            }
        }

        let clusters = self.pack_clusters(&entries, &mut assigned);
        let clusters: Vec<Vec<u8>> = clusters
            .iter()
            .map(|cluster| cluster.encode(self.no_compress, self.compress.as_deref()))
            .collect::<Result<_>>()?;

        let dirents: Vec<Vec<u8>> = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| entry.encode_dirent(&assigned[index]))
            .collect();

        let count = entries.len() as u64;
        let mut position = HEADER_LEN as u64;
        let mime_list_pos = position;
        position += mime_list.len() as u64;
        let url_ptr_pos = position;
        position += 8 * count;
        let title_ptr_pos = position;
        position += 4 * count;
        let cluster_ptr_pos = position;
        position += 8 * clusters.len() as u64;

        let mut dirent_positions = Vec::with_capacity(dirents.len());
        for dirent in &dirents {
            dirent_positions.push(position);
            position += dirent.len() as u64;
        }

        let mut cluster_positions = Vec::with_capacity(clusters.len());
        for cluster in &clusters {
            cluster_positions.push(position);
            position += cluster.len() as u64;
        }
        let checksum_pos = position;

        let mut url_ptrs = Vec::with_capacity(dirents.len() * 8);
        for pos in dirent_positions {
            url_ptrs.extend_from_slice(&pos.to_le_bytes());
        }

        let mut cluster_ptrs = Vec::with_capacity(clusters.len() * 8);
        for pos in cluster_positions {
            cluster_ptrs.extend_from_slice(&pos.to_le_bytes());
        }

        let title_ptrs = title_pointers(&entries);

        let mut header = Header {
            uuid: derive_uuid(&entries),
            article_count: entries.len() as u32,
            cluster_count: clusters.len() as u32,
            url_ptr_pos,
            title_ptr_pos,
            cluster_ptr_pos,
            mime_list_pos,
            main_page: NO_MAIN_PAGE,
            layout_page: NO_MAIN_PAGE,
            checksum_pos,
        };
        if let Some(main_key) = &self.main_key
            && let Some(&index) = by_key.get(main_key)
        {
            header.main_page = index;
        }

        Ok(Plan {
            header: header.to_bytes().to_vec(),
            mime_list,
            url_ptrs,
            title_ptrs,
            cluster_ptrs,
            dirents,
            clusters,
        })
    }

    fn build_mime_list(entries: &[&Entry]) -> (Vec<u8>, HashMap<String, u16>) {
        let mut mimes = Vec::new();
        let mut indexes = HashMap::new();
        for entry in entries {
            if entry.redirect.is_some() || indexes.contains_key(&entry.mime) {
                continue;
            }
            let index = u16::try_from(mimes.len()).expect("fewer than 65536 MIME types");
            indexes.insert(entry.mime.clone(), index);
            mimes.push(entry.mime.clone());
        }

        let mut bytes = Vec::new();
        for mime in mimes {
            bytes.extend_from_slice(mime.as_bytes());
            bytes.push(0);
        }
        bytes.push(0);
        (bytes, indexes)
    }

    fn pack_clusters(&self, entries: &[&Entry], assigned: &mut [Assigned]) -> Vec<ClusterBuf> {
        let mut clusters: Vec<ClusterBuf> = Vec::new();
        let mut current_text: Option<usize> = None;
        let mut current_binary: Option<usize> = None;

        for (index, entry) in entries.iter().enumerate() {
            if entry.redirect.is_some() {
                continue;
            }
            let text = is_text_mime(&entry.mime);
            let (target, compression) = if text {
                (&mut current_text, COMPRESSION_ZSTD)
            } else {
                (&mut current_binary, COMPRESSION_NONE)
            };
            add_to_cluster(
                &mut clusters,
                target,
                compression,
                &entry.data,
                &mut assigned[index],
            );
        }
        clusters
    }
}

/// A cluster's decoded data section and the compression code the writer will use.
#[derive(Debug)]
struct ClusterBuf {
    compression: u8,
    blobs: Vec<Vec<u8>>,
    size: usize,
}

impl ClusterBuf {
    fn encode(&self, no_compress: bool, compress: Option<&Compressor>) -> Result<Vec<u8>> {
        let n = self.blobs.len();
        let table_len = 4 * (n + 1);
        let total = table_len + self.blobs.iter().map(Vec::len).sum::<usize>();
        let mut data = Vec::with_capacity(total);
        let mut offset = table_len as u32;
        data.extend_from_slice(&offset.to_le_bytes());
        for blob in &self.blobs {
            offset += blob.len() as u32;
            data.extend_from_slice(&offset.to_le_bytes());
        }
        for blob in &self.blobs {
            data.extend_from_slice(blob);
        }

        let compression = if no_compress {
            COMPRESSION_NONE
        } else {
            self.compression
        };
        let payload = if compression == COMPRESSION_ZSTD {
            match compress {
                Some(compress) => compress(&data)?,
                None => codec::encode(&data)?,
            }
        } else {
            data
        };

        let mut out = Vec::with_capacity(1 + payload.len());
        out.push(compression);
        out.extend_from_slice(&payload);
        Ok(out)
    }
}

fn add_to_cluster(
    clusters: &mut Vec<ClusterBuf>,
    current: &mut Option<usize>,
    compression: u8,
    data: &[u8],
    assigned: &mut Assigned,
) {
    if let Some(index) = *current
        && clusters[index].size >= MAX_CLUSTER_CONTENT
    {
        *current = None;
    }
    let index = match *current {
        Some(index) => index,
        None => {
            clusters.push(ClusterBuf {
                compression,
                blobs: Vec::new(),
                size: 0,
            });
            let index = clusters.len() - 1;
            *current = Some(index);
            index
        }
    };

    let cluster = &mut clusters[index];
    assigned.cluster = index as u32;
    assigned.blob = cluster.blobs.len() as u32;
    cluster.size += data.len();
    cluster.blobs.push(data.to_vec());
}

#[derive(Debug, Default, Clone)]
struct Assigned {
    mime_idx: u16,
    cluster: u32,
    blob: u32,
    target_index: u32,
}

impl Entry {
    fn encode_dirent(&self, assigned: &Assigned) -> Vec<u8> {
        let mut out = Vec::with_capacity(16 + self.url.len() + self.title.len() + 2);
        if self.redirect.is_some() {
            let mut head = [0u8; 12];
            head[0..2].copy_from_slice(&REDIRECT_ENTRY.to_le_bytes());
            head[3] = self.namespace;
            head[8..12].copy_from_slice(&assigned.target_index.to_le_bytes());
            out.extend_from_slice(&head);
        } else {
            let mut head = [0u8; 16];
            head[0..2].copy_from_slice(&assigned.mime_idx.to_le_bytes());
            head[3] = self.namespace;
            head[8..12].copy_from_slice(&assigned.cluster.to_le_bytes());
            head[12..16].copy_from_slice(&assigned.blob.to_le_bytes());
            out.extend_from_slice(&head);
        }
        out.extend_from_slice(self.url.as_bytes());
        out.push(0);
        out.extend_from_slice(self.title.as_bytes());
        out.push(0);
        out
    }
}

fn title_pointers(entries: &[&Entry]) -> Vec<u8> {
    let mut order: Vec<u32> = (0..entries.len() as u32).collect();
    order.sort_by(|&a, &b| {
        let left = entries[a as usize];
        let right = entries[b as usize];
        (left.namespace, left.title.as_str())
            .cmp(&(right.namespace, right.title.as_str()))
            .then(a.cmp(&b))
    });

    let mut bytes = Vec::with_capacity(order.len() * 4);
    for index in order {
        bytes.extend_from_slice(&index.to_le_bytes());
    }
    bytes
}

fn derive_uuid(entries: &[&Entry]) -> [u8; 16] {
    let mut hasher = Md5::new();
    for entry in entries {
        hasher.update(entry.key());
        hasher.update((entry.data.len() as u64).to_le_bytes());
        hasher.update(&entry.data);
    }
    let mut uuid = [0u8; 16];
    uuid.copy_from_slice(&hasher.finalize());
    uuid
}

fn is_text_mime(mime: &str) -> bool {
    matches!(
        mime,
        "application/json"
            | "application/xml"
            | "application/javascript"
            | "application/x-javascript"
    ) || mime.starts_with("text/")
        || mime.ends_with("+xml")
}

#[derive(Debug)]
struct Plan {
    header: Vec<u8>,
    mime_list: Vec<u8>,
    url_ptrs: Vec<u8>,
    title_ptrs: Vec<u8>,
    cluster_ptrs: Vec<u8>,
    dirents: Vec<Vec<u8>>,
    clusters: Vec<Vec<u8>>,
}

// Keep the imported constant in the public contract without an unused warning when the writer does
// not emit a layout page.

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Writer {
        let mut writer = Writer::new();
        writer.add_content(
            ns::CONTENT,
            "index.html",
            "Home",
            "text/html",
            b"<!doctype html><h1>home</h1>".to_vec(),
        );
        writer.add_content(
            ns::CONTENT,
            "style.css",
            "",
            "text/css",
            b"body { color: black }".to_vec(),
        );
        writer.add_content(
            ns::CONTENT,
            "logo.png",
            "",
            "image/png",
            b"\x89PNG\r\n\x1a\n".to_vec(),
        );
        writer.set_main_page(ns::CONTENT, "index.html");
        writer.add_redirect(ns::WELL_KNOWN, "mainPage", "", ns::CONTENT, "index.html");
        writer.add_metadata("Title", "Test archive");
        writer
    }

    #[test]
    fn a_duplicate_key_replaces_not_appends() {
        let mut writer = Writer::new();
        writer.add_content(ns::CONTENT, "a", "", "text/plain", b"first".to_vec());
        writer.add_content(ns::CONTENT, "a", "", "text/plain", b"second".to_vec());
        assert_eq!(writer.len(), 1);
        let bytes = writer.to_bytes().expect("write");
        let reader = crate::Reader::new(crate::BytesSource::new(bytes)).expect("read");
        let blob = reader.get(ns::CONTENT, "a").expect("entry");
        assert_eq!(blob.data, b"second");
    }

    #[test]
    fn an_empty_title_and_mime_get_defaults() {
        let mut writer = Writer::new();
        writer.add_content(ns::CONTENT, "page", "", "", b"x".to_vec());
        let bytes = writer.to_bytes().expect("write");
        let reader = crate::Reader::new(crate::BytesSource::new(bytes)).expect("read");
        let entry = reader.entry_at(0).expect("entry");
        assert_eq!(entry.title, "page");
        assert_eq!(entry.mime_type, "application/octet-stream");
    }

    #[test]
    fn entries_are_sorted_by_namespace_then_url() {
        let mut writer = Writer::new();
        writer.add_content(ns::METADATA, "Title", "", "text/plain", b"t".to_vec());
        writer.add_content(ns::CONTENT, "z", "", "text/plain", b"z".to_vec());
        writer.add_content(ns::CONTENT, "a", "", "text/plain", b"a".to_vec());
        let bytes = writer.to_bytes().expect("write");
        let reader = crate::Reader::new(crate::BytesSource::new(bytes)).expect("read");
        let urls: Vec<_> = (0..reader.count())
            .map(|i| reader.entry_at(i).expect("entry").url)
            .collect();
        assert_eq!(urls, ["a", "z", "Title"]);
    }

    #[test]
    fn a_dangling_redirect_is_refused() {
        let mut writer = Writer::new();
        writer.add_redirect(ns::WELL_KNOWN, "mainPage", "", ns::CONTENT, "missing");
        let error = writer.to_bytes().expect_err("must refuse");
        assert!(matches!(error, Error::MissingRedirectTarget { .. }));
    }

    #[test]
    fn clusters_split_on_type() {
        let bytes = sample().to_bytes().expect("write");
        let reader = crate::Reader::new(crate::BytesSource::new(bytes)).expect("read");
        assert_eq!(reader.header().cluster_count, 2);
    }

    #[test]
    fn two_writes_of_one_input_are_byte_identical() {
        let first = sample().to_bytes().expect("first");
        let second = sample().to_bytes().expect("second");
        assert_eq!(first, second);
    }

    #[test]
    fn one_changed_byte_changes_the_uuid() {
        let first = sample().to_bytes().expect("first");
        let mut changed = sample();
        changed.add_content(
            ns::CONTENT,
            "index.html",
            "Home",
            "text/html",
            b"changed".to_vec(),
        );
        let second = changed.to_bytes().expect("second");
        let a = crate::Reader::new(crate::BytesSource::new(first))
            .expect("read")
            .header()
            .uuid;
        let b = crate::Reader::new(crate::BytesSource::new(second))
            .expect("read")
            .header()
            .uuid;
        assert_ne!(a, b);
    }

    #[test]
    fn no_compress_marks_every_cluster_raw() {
        let mut writer = sample();
        writer.set_no_compress(true);
        let bytes = writer.to_bytes().expect("write");
        let reader = crate::Reader::new(crate::BytesSource::new(bytes)).expect("read");
        for cluster in 0..reader.header().cluster_count {
            assert_eq!(
                reader
                    .cluster_compression_for_test(cluster)
                    .expect("cluster"),
                COMPRESSION_NONE
            );
        }
    }

    #[test]
    fn text_mime_types_are_recognised() {
        assert!(is_text_mime("text/html"));
        assert!(is_text_mime("application/json"));
        assert!(is_text_mime("image/svg+xml"));
        assert!(!is_text_mime("image/png"));
        assert!(!is_text_mime("application/octet-stream"));
    }
}
