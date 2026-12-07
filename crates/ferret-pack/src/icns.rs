//! A minimal macOS `.icns` encoder.
//!
//! Since OS X 10.7 an `.icns` may store a PNG per size, so this never touches the old packed-RGBA
//! formats. The retina-era OSTypes cover 16 through 1024 pixels; Finder, the Dock and Cmd-Tab pick
//! what they need.

use image::DynamicImage;

use crate::icon;

/// `(OSType, pixels)` pairs for the sizes macOS asks for.
const SIZES: &[(&[u8; 4], u32)] = &[
    (b"icp4", 16),
    (b"icp5", 32),
    (b"icp6", 64),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024),
];

/// Encode a source image as an `.icns`.
#[must_use]
pub fn encode(image: &DynamicImage) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    for (os_type, size) in SIZES {
        let png = icon::encode_png(image, *size)?;
        body.extend_from_slice(*os_type);
        body.extend_from_slice(&(8 + png.len() as u32).to_be_bytes());
        body.extend_from_slice(&png);
    }

    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&(8 + body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    Some(out)
}

/// Decode an `.icns` produced by [`encode`], for round-trip tests.
#[cfg(test)]
fn decode(bytes: &[u8]) -> Option<Vec<(Vec<u8>, Vec<u8>)>> {
    if !bytes.starts_with(b"icns") || bytes.len() < 8 {
        return None;
    }
    let total = u32::from_be_bytes(bytes[4..8].try_into().expect("four bytes")) as usize;
    if total > bytes.len() {
        return None;
    }
    let mut out = Vec::new();
    let mut at = 8;
    while at + 8 <= total {
        let os_type = bytes[at..at + 4].to_vec();
        let length =
            u32::from_be_bytes(bytes[at + 4..at + 8].try_into().expect("four bytes")) as usize;
        if length < 8 || at + length > total {
            return None;
        }
        out.push((os_type, bytes[at + 8..at + length].to_vec()));
        at += length;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn every_standard_size_is_present() {
        let image =
            DynamicImage::ImageRgba8(ImageBuffer::from_pixel(64, 64, Rgba([10, 20, 30, 255])));
        let bytes = encode(&image).expect("icns");
        assert!(bytes.starts_with(b"icns"));
        let entries = decode(&bytes).expect("decode");
        assert_eq!(entries.len(), SIZES.len());
        for (os_type, png) in entries {
            assert!(png.starts_with(b"\x89PNG"), "{os_type:?}");
        }
    }
}
