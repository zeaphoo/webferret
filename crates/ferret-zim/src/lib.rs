//! The ZIM offline-archive format: a fixed header, three pointer lists, URL-ordered directory
//! entries, compressed content clusters and a trailing MD5.
//!
//! The format is documented at <https://wiki.openzim.org/wiki/ZIM_file_format>. This crate
//! implements the subset a web mirror needs: one `C` content namespace, `M` metadata, a
//! `W/mainPage` redirect, zstd or stored clusters, and 32- or 64-bit cluster offsets on read.
//!
//! [`Writer`] is deterministic: identical entries produce identical bytes, because the UUID is
//! derived from the entries and the caller supplies the metadata that would otherwise come from a
//! clock. [`Reader`] is read-only and caches decompressed clusters so a page and its assets can be
//! served from one archive without inflating the same cluster twice.

#![forbid(unsafe_code)]

pub mod codec;
pub mod format;
pub mod reader;
pub mod writer;

pub use format::{
    COMPRESSION_NONE, COMPRESSION_XZ, COMPRESSION_ZSTD, EXTENDED_FLAG, HEADER_LEN, Header, MAGIC,
    MAJOR_VERSION, MINOR_VERSION, NO_MAIN_PAGE, REDIRECT_ENTRY, ns,
};
pub use reader::{Blob, BytesSource, Entry, FileSource, Reader, Section, Source};
pub use writer::Writer;

/// Everything that can go wrong while reading or writing an archive.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The underlying source could not be read or written.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// The first four bytes are not the ZIM magic.
    #[error("not a ZIM file: bad magic")]
    BadMagic,

    /// The archive's major/minor version is not one this reader understands.
    #[error("unsupported ZIM version {major}.{minor}")]
    UnsupportedVersion {
        /// Major version from the header.
        major: u16,
        /// Minor version from the header.
        minor: u16,
    },

    /// A header offset or count is internally inconsistent.
    #[error("inconsistent ZIM header: {0}")]
    InconsistentHeader(&'static str),

    /// The file ended before a structure was complete.
    #[error("archive is truncated")]
    Truncated,

    /// A MIME list or a directory string was not NUL-terminated.
    #[error("unterminated string at offset {0}")]
    UnterminatedString(u64),

    /// A directory index was beyond the article count.
    #[error("directory entry {0} is out of range")]
    EntryOutOfRange(u32),

    /// A redirect named a target that does not exist.
    #[error("redirect {from:?} points at missing target {to:?}")]
    MissingRedirectTarget {
        /// The redirect's own key.
        from: String,
        /// The missing target key.
        to: String,
    },

    /// Redirects pointed at each other for longer than the hop limit.
    #[error("redirect loop at {key:?}")]
    RedirectLoop {
        /// The key where the loop was detected.
        key: String,
    },

    /// No entry exists for the requested namespace and URL.
    #[error("entry not found: {namespace}/{url}")]
    NotFound {
        /// The namespace byte, rendered as a character.
        namespace: char,
        /// The URL that was looked up.
        url: String,
    },

    /// A cluster uses a compression code this reader does not implement (XZ).
    #[error("cluster {cluster} uses unsupported compression {compression}")]
    UnsupportedCompression {
        /// Cluster index.
        cluster: u32,
        /// Compression code from the cluster's info byte.
        compression: u8,
    },

    /// A cluster's start or end position is outside the archive.
    #[error("cluster {0} is out of bounds")]
    ClusterOutOfBounds(u32),

    /// A cluster's blob offset table does not describe a valid slice.
    #[error("bad blob offsets in cluster {0}")]
    BadBlobOffsets(u32),

    /// A cluster's data was not valid zstd.
    #[error("cluster {0} is not valid zstd: {1}")]
    BadCompression(u32, String),
}

/// The crate's result alias.
pub type Result<T> = std::result::Result<T, Error>;
