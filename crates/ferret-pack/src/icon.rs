//! Favicon discovery and the 48×48 PNG that ZIM readers show for a book.
//!
//! A mirror usually has an `apple-touch-icon.png` (large and square-ish) and a `favicon.ico`
//! (small and often BMP-in-ICO). The large PNG is preferred because a 16px icon upscaled to a
//! library thumbnail is a smear. Discovery is best-effort: no icon means the archive ships without
//! one, never that the pack fails.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use walkdir::WalkDir;

/// Icon names in preference order, best first.
const NAMES: &[&str] = &[
    "apple-touch-icon-precomposed.png",
    "apple-touch-icon.png",
    "icon.png",
    "favicon.png",
    "favicon.ico",
];

/// The icon chosen for a mirror.
#[derive(Debug, Clone)]
pub struct Icon {
    /// The source file.
    pub path: PathBuf,
    /// The decoded image.
    pub image: DynamicImage,
}

/// Find the best icon under `mirror`, or `None` when nothing decodes.
#[must_use]
pub fn find(mirror: &Path) -> Option<Icon> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for entry in WalkDir::new(mirror).into_iter().flatten() {
        if entry.file_type().is_file() {
            candidates.push(entry.into_path());
        }
    }
    candidates.sort_by_key(|path| {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let rank = NAMES
            .iter()
            .position(|candidate| *candidate == name)
            .unwrap_or(usize::MAX);
        (rank, path.components().count())
    });

    for path in candidates {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !NAMES.contains(&name.as_str()) {
            continue;
        }
        if let Ok(image) = image::open(&path) {
            return Some(Icon { path, image });
        }
    }
    None
}

/// Render the best icon to a 48×48 PNG, or `None` when the mirror has no usable icon.
#[must_use]
pub fn favicon48(mirror: &Path) -> Option<Vec<u8>> {
    let icon = find(mirror)?;
    let square = scale_square(&icon.image, 48);
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(square)
        .write_to(&mut out, ImageFormat::Png)
        .ok()?;
    Some(out.into_inner())
}

/// Encode an image as a square PNG at `size`.
pub fn encode_png(image: &DynamicImage, size: u32) -> Option<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(scale_square(image, size))
        .write_to(&mut out, ImageFormat::Png)
        .ok()?;
    Some(out.into_inner())
}

/// Scale an image into a transparent square, preserving aspect ratio and centring it.
pub(crate) fn scale_square(image: &DynamicImage, size: u32) -> RgbaImage {
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    let side = width.max(height).max(1);
    let mut canvas = RgbaImage::from_pixel(side, side, Rgba([0, 0, 0, 0]));
    let x = i64::from((side - width) / 2);
    let y = i64::from((side - height) / 2);
    image::imageops::overlay(&mut canvas, &rgba, x, y);
    image::imageops::resize(&canvas, size, size, FilterType::Lanczos3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    fn temp_dir(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "ferret-icon-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).expect("dir");
        root
    }

    fn write_png(path: &Path, width: u32, height: u32) {
        let image: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(width, height, Rgba([120, 40, 200, 255]));
        image.save(path).expect("png");
    }

    #[test]
    fn a_large_touch_icon_is_preferred_over_a_favicon() {
        let root = temp_dir("rank");
        std::fs::create_dir_all(root.join("_ferret/example.com")).expect("nested");
        write_png(&root.join("favicon.ico"), 16, 16);
        write_png(&root.join("apple-touch-icon.png"), 180, 180);
        let icon = find(&root).expect("icon");
        assert!(icon.path.ends_with("apple-touch-icon.png"));
        let png = favicon48(&root).expect("favicon");
        let decoded = image::load_from_memory(&png).expect("png");
        assert_eq!((decoded.width(), decoded.height()), (48, 48));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_wide_icon_is_centred_in_a_square() {
        let root = temp_dir("wide");
        write_png(&root.join("icon.png"), 96, 48);
        let png = favicon48(&root).expect("favicon");
        let decoded = image::load_from_memory(&png).expect("png");
        assert_eq!((decoded.width(), decoded.height()), (48, 48));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_mirror_without_an_icon_has_no_favicon() {
        let root = temp_dir("none");
        std::fs::write(root.join("index.html"), b"<h1>x</h1>").expect("html");
        assert!(favicon48(&root).is_none());
        let _ = std::fs::remove_dir_all(root);
    }
}
