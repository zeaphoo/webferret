//! File-extension to MIME type.
//!
//! A ZIM entry records the type a reader should use. The table below covers the types a web mirror
//! actually produces; `mime_guess` handles the long tail, and an unknown extension is a generic
//! binary rather than an empty string.

/// The MIME type for a mirror-relative path.
#[must_use]
pub fn for_path(path: &str) -> String {
    let extension = path
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();

    if let Some(mime) = known(&extension) {
        return mime.to_string();
    }

    mime_guess::from_path(path)
        .first_or_octet_stream()
        .essence_str()
        .to_string()
}

fn known(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "html" | "htm" => "text/html",
        "xhtml" => "application/xhtml+xml",
        "css" => "text/css",
        "js" | "mjs" => "application/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "md" => "text/markdown",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "eot" => "application/vnd.ms-fontobject",
        "pdf" => "application/pdf",
        "wasm" => "application/wasm",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        _ => return None,
    })
}

/// Whether a MIME type is worth zstd compression. Mirrors `ferret-zim`'s cluster policy; the packer
/// uses it only for the `Counter` metadata, because the writer makes the cluster decision.
#[must_use]
pub fn is_text(mime: &str) -> bool {
    mime.starts_with("text/")
        || matches!(
            mime,
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/x-javascript"
        )
        || mime.ends_with("+xml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_common_web_types_are_mapped() {
        assert_eq!(for_path("index.html"), "text/html");
        assert_eq!(for_path("a/b/style.CSS"), "text/css");
        assert_eq!(for_path("logo.png"), "image/png");
        assert_eq!(for_path("font.woff2"), "font/woff2");
        assert_eq!(for_path("app.wasm"), "application/wasm");
    }

    #[test]
    fn an_unknown_extension_is_octet_stream() {
        assert_eq!(for_path("thing.qqq"), "application/octet-stream");
        assert_eq!(for_path("no-extension"), "application/octet-stream");
    }

    #[test]
    fn text_detection_covers_structured_xml() {
        assert!(is_text("text/html"));
        assert!(is_text("image/svg+xml"));
        assert!(is_text("application/json"));
        assert!(!is_text("image/png"));
    }
}
