//! The fixed parts of the format: the 80-byte header, namespace bytes, compression codes and the
//! sentinels that mark redirects.
//!
//! All integers are little-endian. The header records absolute file positions, so the writer assigns
//! every position before it emits a byte.

use crate::{Error, Result};

/// The first four bytes of every ZIM file.
pub const MAGIC: u32 = 0x044D_495A;

/// The major version this writer emits and this reader accepts.
pub const MAJOR_VERSION: u16 = 5;

/// Minor version 1 is the single-namespace scheme: content lives under `C`, metadata under `M`.
pub const MINOR_VERSION: u16 = 1;

/// The header is a fixed 80 bytes at offset zero.
pub const HEADER_LEN: usize = 80;

/// The `main_page`/`layout_page` value meaning "none".
pub const NO_MAIN_PAGE: u32 = u32::MAX;

/// Namespace bytes in the minor-version-1 scheme.
pub mod ns {
    /// Pages and assets.
    pub const CONTENT: u8 = b'C';
    /// `Title`, `Language`, `Date`, and the rest of the archive metadata.
    pub const METADATA: u8 = b'M';
    /// Well-known entries such as the `mainPage` redirect.
    pub const WELL_KNOWN: u8 = b'W';
    /// Search indexes. The standard namespace is used for a private Tantivy index.
    pub const SEARCH: u8 = b'X';
}

/// A cluster stored without compression.
pub const COMPRESSION_NONE: u8 = 1;
/// A cluster stored as XZ/LZMA2. The reader accepts it; the writer never emits it.
pub const COMPRESSION_XZ: u8 = 4;
/// A cluster stored as zstd. This is what the writer uses for text.
pub const COMPRESSION_ZSTD: u8 = 5;

/// Bit 4 of a cluster's info byte: its blob offsets are 64-bit rather than 32-bit.
pub const EXTENDED_FLAG: u8 = 0x10;

/// The MIME-index sentinel that marks a redirect entry.
pub const REDIRECT_ENTRY: u16 = 0xFFFF;
/// The MIME-index sentinel that marks a link target. Written only by other producers.
pub const LINK_TARGET_ENTRY: u16 = 0xFFFE;
/// The MIME-index sentinel that marks a deleted entry. Written only by other producers.
pub const DELETED_ENTRY: u16 = 0xFFFD;

/// The decoded ZIM header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// Content-derived UUID, sixteen bytes.
    pub uuid: [u8; 16],
    /// Number of directory entries, redirects included.
    pub article_count: u32,
    /// Number of content clusters.
    pub cluster_count: u32,
    /// Absolute position of the URL pointer list.
    pub url_ptr_pos: u64,
    /// Absolute position of the title pointer list.
    pub title_ptr_pos: u64,
    /// Absolute position of the cluster pointer list.
    pub cluster_ptr_pos: u64,
    /// Absolute position of the MIME-type list.
    pub mime_list_pos: u64,
    /// Directory index of the main page, or [`NO_MAIN_PAGE`].
    pub main_page: u32,
    /// Directory index of the layout page, or [`NO_MAIN_PAGE`].
    pub layout_page: u32,
    /// Absolute position of the trailing MD5.
    pub checksum_pos: u64,
}

impl Header {
    /// Decode an 80-byte header. Version and offset consistency are checked by the reader.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER_LEN {
            return Err(Error::Truncated);
        }
        if u32::from_le_bytes(bytes[0..4].try_into().expect("four bytes")) != MAGIC {
            return Err(Error::BadMagic);
        }
        let mut uuid = [0u8; 16];
        uuid.copy_from_slice(&bytes[8..24]);
        Ok(Self {
            uuid,
            article_count: u32::from_le_bytes(bytes[24..28].try_into().expect("four bytes")),
            cluster_count: u32::from_le_bytes(bytes[28..32].try_into().expect("four bytes")),
            url_ptr_pos: u64::from_le_bytes(bytes[32..40].try_into().expect("eight bytes")),
            title_ptr_pos: u64::from_le_bytes(bytes[40..48].try_into().expect("eight bytes")),
            cluster_ptr_pos: u64::from_le_bytes(bytes[48..56].try_into().expect("eight bytes")),
            mime_list_pos: u64::from_le_bytes(bytes[56..64].try_into().expect("eight bytes")),
            main_page: u32::from_le_bytes(bytes[64..68].try_into().expect("four bytes")),
            layout_page: u32::from_le_bytes(bytes[68..72].try_into().expect("four bytes")),
            checksum_pos: u64::from_le_bytes(bytes[72..80].try_into().expect("eight bytes")),
        })
    }

    /// Encode the header to its 80 wire bytes.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; HEADER_LEN] {
        let mut b = [0u8; HEADER_LEN];
        b[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        b[4..6].copy_from_slice(&MAJOR_VERSION.to_le_bytes());
        b[6..8].copy_from_slice(&MINOR_VERSION.to_le_bytes());
        b[8..24].copy_from_slice(&self.uuid);
        b[24..28].copy_from_slice(&self.article_count.to_le_bytes());
        b[28..32].copy_from_slice(&self.cluster_count.to_le_bytes());
        b[32..40].copy_from_slice(&self.url_ptr_pos.to_le_bytes());
        b[40..48].copy_from_slice(&self.title_ptr_pos.to_le_bytes());
        b[48..56].copy_from_slice(&self.cluster_ptr_pos.to_le_bytes());
        b[56..64].copy_from_slice(&self.mime_list_pos.to_le_bytes());
        b[64..68].copy_from_slice(&self.main_page.to_le_bytes());
        b[68..72].copy_from_slice(&self.layout_page.to_le_bytes());
        b[72..80].copy_from_slice(&self.checksum_pos.to_le_bytes());
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Header {
        Header {
            uuid: [7; 16],
            article_count: 3,
            cluster_count: 2,
            url_ptr_pos: 100,
            title_ptr_pos: 124,
            cluster_ptr_pos: 136,
            mime_list_pos: 80,
            main_page: 1,
            layout_page: NO_MAIN_PAGE,
            checksum_pos: 900,
        }
    }

    #[test]
    fn the_header_has_the_documented_offsets() {
        let bytes = sample().to_bytes();
        assert_eq!(&bytes[0..4], &MAGIC.to_le_bytes());
        assert_eq!(&bytes[4..6], &MAJOR_VERSION.to_le_bytes());
        assert_eq!(&bytes[6..8], &MINOR_VERSION.to_le_bytes());
        assert_eq!(&bytes[8..24], &[7; 16]);
        assert_eq!(&bytes[24..28], &3u32.to_le_bytes());
        assert_eq!(&bytes[28..32], &2u32.to_le_bytes());
        assert_eq!(&bytes[32..40], &100u64.to_le_bytes());
        assert_eq!(&bytes[40..48], &124u64.to_le_bytes());
        assert_eq!(&bytes[48..56], &136u64.to_le_bytes());
        assert_eq!(&bytes[56..64], &80u64.to_le_bytes());
        assert_eq!(&bytes[64..68], &1u32.to_le_bytes());
        assert_eq!(&bytes[68..72], &NO_MAIN_PAGE.to_le_bytes());
        assert_eq!(&bytes[72..80], &900u64.to_le_bytes());
        assert_eq!(bytes.len(), HEADER_LEN);
    }

    #[test]
    fn a_header_round_trips() {
        let parsed = Header::parse(&sample().to_bytes()).expect("valid header");
        assert_eq!(parsed, sample());
    }

    #[test]
    fn a_bad_magic_is_rejected() {
        let mut bytes = sample().to_bytes();
        bytes[0] = 0;
        assert!(matches!(Header::parse(&bytes), Err(Error::BadMagic)));
    }

    #[test]
    fn a_short_header_is_rejected() {
        assert!(matches!(
            Header::parse(&[0; HEADER_LEN - 1]),
            Err(Error::Truncated)
        ));
    }
}
