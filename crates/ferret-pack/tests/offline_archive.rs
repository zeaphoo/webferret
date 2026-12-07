//! The slice-A proof: a fixture mirror packs into one archive, and both the archive and the
//! directory serve the same content without a browser or a network.

use std::path::{Path, PathBuf};

use ferret_pack::{PackOptions, Target, archive_response, directory_response, pack, pack_bytes};
use ferret_zim::{BytesSource, Reader, ns};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/mirrors/mini")
        .canonicalize()
        .expect("the fixture mirror exists")
}

fn temp_dir(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "ferret-pack-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("temp dir");
    root
}

#[test]
fn the_fixture_packs_and_every_page_and_asset_is_present() {
    let (bytes, stats) = pack_bytes(&fixture(), &PackOptions::default()).expect("pack");
    let reader = Reader::new(BytesSource::new(bytes.clone())).expect("read");
    let urls: Vec<_> = (0..reader.count())
        .map(|index| reader.entry_at(index).expect("entry").url)
        .collect();

    assert!(urls.contains(&"index.html".to_string()));
    assert!(urls.contains(&"docs/start.html".to_string()));
    assert!(urls.contains(&"style.css".to_string()));
    assert!(urls.contains(&"_ferret/assets/mini/logo.png".to_string()));
    assert!(!urls.iter().any(|url| url.ends_with("state.json")));
    assert!(stats.bytes > 0);
}

#[test]
fn the_archive_root_redirects_and_every_path_serves() {
    let (bytes, _) = pack_bytes(&fixture(), &PackOptions::default()).expect("pack");
    let reader = Reader::new(BytesSource::new(bytes)).expect("read");

    let root = archive_response(&reader, "/");
    assert_eq!(root.status, 302);
    assert!(
        root.headers
            .iter()
            .any(|(name, value)| name == "location" && value == "/index.html")
    );

    let page = archive_response(&reader, "/docs/start.html");
    assert_eq!(page.status, 200);
    assert_eq!(page.headers[0].1, "text/html");
    assert!(String::from_utf8_lossy(&page.body).contains("Start"));

    let asset = archive_response(&reader, "/_ferret/assets/mini/logo.png");
    assert_eq!(asset.status, 200);
    assert_eq!(asset.headers[0].1, "image/png");

    assert_eq!(archive_response(&reader, "/missing").status, 404);
}

#[test]
fn the_directory_serves_the_same_content_and_hides_state() {
    let root = fixture();
    assert_eq!(directory_response(&root, "_ferret", "/").status, 200);
    assert_eq!(
        directory_response(&root, "_ferret", "/docs/start.html").status,
        200
    );
    assert_eq!(
        directory_response(&root, "_ferret", "/_ferret/assets/mini/logo.png").status,
        200
    );
    assert_eq!(
        directory_response(&root, "_ferret", "/_ferret/state.json").status,
        404
    );
    assert_eq!(
        directory_response(&root, "_ferret", "/../Cargo.toml").status,
        404
    );
}

#[test]
fn packing_to_a_file_is_deterministic_and_leaves_a_readable_archive() {
    let out = temp_dir("file");
    let first = out.join("first.zim");
    let second = out.join("second.zim");
    let options = PackOptions {
        out: Some(first.clone()),
        ..PackOptions::default()
    };
    let outcome = pack(&fixture(), &options).expect("first pack");
    assert_eq!(outcome.path, first);
    let options = PackOptions {
        out: Some(second.clone()),
        ..PackOptions::default()
    };
    pack(&fixture(), &options).expect("second pack");

    assert_eq!(
        std::fs::read(&first).expect("first bytes"),
        std::fs::read(&second).expect("second bytes")
    );
    let reader = Reader::open(&first).expect("open the packed file");
    assert_eq!(
        reader.main_page_ref(),
        Some((ns::CONTENT, "index.html".to_string()))
    );
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn open_classifies_the_fixture_directory() {
    assert_eq!(
        Target::classify(fixture()).expect("classify"),
        Target::Directory(fixture())
    );
}
