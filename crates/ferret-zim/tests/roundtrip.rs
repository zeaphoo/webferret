//! Round-trip tests that exercise the writer and reader through the public API.
//!
//! These live outside the crate so they cannot accidentally depend on a private helper: everything
//! asserted here is what a caller sees.

use std::sync::Arc;

use ferret_zim::{BytesSource, Reader, Section, Source, Writer, ns};

fn archive() -> Writer {
    let mut writer = Writer::new();
    writer.add_content(
        ns::CONTENT,
        "index.html",
        "Home",
        "text/html",
        b"<!doctype html><html><body><h1>home</h1></body></html>".to_vec(),
    );
    writer.add_content(
        ns::CONTENT,
        "docs/index.html",
        "Docs",
        "text/html",
        b"<!doctype html><html><body><h1>docs</h1></body></html>".to_vec(),
    );
    writer.add_content(
        ns::CONTENT,
        "assets/site.css",
        "",
        "text/css",
        b"body { color: #111 }".to_vec(),
    );
    writer.add_content(
        ns::CONTENT,
        "assets/logo.png",
        "",
        "image/png",
        b"\x89PNG\r\n\x1a\nrest".to_vec(),
    );
    writer.add_metadata("Title", "Fixture archive");
    writer.add_metadata("Language", "eng");
    writer.add_redirect(ns::WELL_KNOWN, "mainPage", "", ns::CONTENT, "index.html");
    writer.set_main_page(ns::CONTENT, "index.html");
    writer
}

#[test]
fn a_file_archive_round_trips_through_the_public_api() {
    let bytes = archive().to_bytes().expect("write");
    let path = std::env::temp_dir().join(format!(
        "ferret-zim-roundtrip-{}-{}.zim",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::write(&path, &bytes).expect("write file");

    let reader = Reader::open(&path).expect("open");
    assert_eq!(reader.count(), 7);
    assert_eq!(
        reader.mime_types(),
        &[
            "image/png".to_string(),
            "text/css".into(),
            "text/html".into(),
            "text/plain".into()
        ]
    );
    assert_eq!(
        reader
            .get(ns::CONTENT, "docs/index.html")
            .expect("page")
            .title,
        "Docs"
    );
    assert_eq!(
        reader
            .get(ns::CONTENT, "assets/logo.png")
            .expect("asset")
            .data,
        b"\x89PNG\r\n\x1a\nrest"
    );
    assert_eq!(
        reader
            .get(ns::WELL_KNOWN, "mainPage")
            .expect("redirect")
            .url,
        "index.html"
    );
    assert_eq!(
        reader.get(ns::METADATA, "Title").expect("metadata").data,
        b"Fixture archive"
    );

    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_section_reads_the_same_archive_as_a_prefix() {
    // The future embedded-viewer mode treats the bytes after a trailer as an archive. A section
    // starts at a non-zero offset and must behave like the same bytes read from zero.
    let bytes = archive().to_bytes().expect("write");
    let prefix = b"executable-prefix".to_vec();
    let mut combined = prefix.clone();
    combined.extend_from_slice(&bytes);

    let source = Arc::new(BytesSource::new(combined));
    let section = Section::new(source, prefix.len() as u64, bytes.len() as u64).expect("section");
    let reader = Reader::new(section).expect("read section");
    assert_eq!(reader.count(), 7);
    assert_eq!(
        reader.get(ns::CONTENT, "index.html").expect("page").data,
        b"<!doctype html><html><body><h1>home</h1></body></html>"
    );
}

#[test]
fn text_and_binary_large_blobs_cross_the_cluster_cap() {
    let mut writer = Writer::new();
    let text = "a".repeat(3 * 1024 * 1024);
    let binary = vec![0xA5u8; 3 * 1024 * 1024];
    writer.add_content(
        ns::CONTENT,
        "big.html",
        "Big",
        "text/html",
        text.as_bytes().to_vec(),
    );
    writer.add_content(
        ns::CONTENT,
        "big.bin",
        "Big binary",
        "application/octet-stream",
        binary.clone(),
    );
    writer.add_content(
        ns::CONTENT,
        "small.html",
        "Small",
        "text/html",
        b"small".to_vec(),
    );

    let reader = Reader::new(BytesSource::new(writer.to_bytes().expect("write"))).expect("read");
    assert_eq!(
        reader
            .get(ns::CONTENT, "big.html")
            .expect("text")
            .data
            .len(),
        3 * 1024 * 1024
    );
    assert_eq!(
        reader.get(ns::CONTENT, "big.bin").expect("binary").data,
        binary
    );
    assert_eq!(
        reader.get(ns::CONTENT, "small.html").expect("small").data,
        b"small"
    );
}

#[test]
fn an_archive_without_a_main_page_says_so() {
    let mut writer = Writer::new();
    writer.add_content(ns::CONTENT, "only.txt", "", "text/plain", b"only".to_vec());
    let reader = Reader::new(BytesSource::new(writer.to_bytes().expect("write"))).expect("read");
    assert_eq!(reader.main_page_ref(), None);
    assert!(reader.main_page().is_err());
}

#[test]
fn the_trailing_checksum_covers_the_preceding_bytes() {
    use md5::{Digest, Md5};

    let bytes = archive().to_bytes().expect("write");
    let split = bytes.len() - 16;
    let mut hasher = Md5::new();
    hasher.update(&bytes[..split]);
    let expected: [u8; 16] = hasher.finalize().into();
    assert_eq!(&bytes[split..], &expected);
}

#[test]
fn an_empty_archive_is_still_a_valid_archive() {
    let reader =
        Reader::new(BytesSource::new(Writer::new().to_bytes().expect("write"))).expect("read");
    assert_eq!(reader.count(), 0);
    assert_eq!(reader.mime_types(), &[] as &[String]);
    assert_eq!(reader.main_page_ref(), None);
}

#[test]
fn a_source_can_be_read_without_being_a_file() {
    let bytes = archive().to_bytes().expect("write");
    let source = BytesSource::new(bytes);
    assert_eq!(source.len(), source.len());
    assert!(!source.is_empty());
    let mut first = [0u8; 4];
    assert_eq!(source.read_at(&mut first, 0).expect("read"), 4);
    assert_eq!(&first, &ferret_zim::MAGIC.to_le_bytes());
}
