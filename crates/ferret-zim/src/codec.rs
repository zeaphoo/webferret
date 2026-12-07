//! The zstd codec used by text clusters.
//!
//! The format names the codec, so there is one encoder and one decoder for the whole process and no
//! tuning exposed to callers. The level is fixed so repacking the same mirror on the same build
//! produces the same bytes.

use std::io::Read;

use crate::{Error, Result};

/// Fixed compression level. Three is the middle of zstd's normal range: text shrinks usefully and a
/// pack of thousands of small files does not spend most of its time in the compressor.
const LEVEL: i32 = 3;

/// Compress a cluster's data section.
pub fn encode(input: &[u8]) -> Result<Vec<u8>> {
    zstd::stream::encode_all(input, LEVEL).map_err(Error::Io)
}

/// Decompress a zstd cluster.
pub fn decode(input: &[u8]) -> Result<Vec<u8>> {
    let mut decoder = zstd::stream::Decoder::new(input).map_err(Error::Io)?;
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).map_err(Error::Io)?;
    Ok(out)
}

/// Decompress an XZ/LZMA2 cluster. Older ZIM writers use this codec; this writer never emits it.
pub fn decode_xz(input: &[u8]) -> Result<Vec<u8>> {
    let mut decoder = xz2::read::XzDecoder::new(input);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).map_err(Error::Io)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zstd_round_trips() {
        let body = b"<html><body>the same bytes come back</body></html>".repeat(100);
        let encoded = encode(&body).expect("encode");
        assert_ne!(encoded, body);
        assert_eq!(decode(&encoded).expect("decode"), body);
    }

    #[test]
    fn an_empty_body_round_trips() {
        let encoded = encode(b"").expect("encode");
        assert_eq!(decode(&encoded).expect("decode"), b"");
    }

    #[test]
    fn an_xz_cluster_decodes() {
        use std::io::Write;
        let body = b"<html>older ZIM writers use xz</html>".repeat(20);
        let mut encoder = xz2::write::XzEncoder::new(Vec::new(), 6);
        encoder.write_all(&body).expect("encode xz");
        let encoded = encoder.finish().expect("finish xz");
        assert_eq!(decode_xz(&encoded).expect("decode xz"), body);
    }
}
