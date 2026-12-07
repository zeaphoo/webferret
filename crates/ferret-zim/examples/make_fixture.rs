//! Write a small archive for manual inspection.
//!
//! ```sh
//! cargo run -p ferret-zim --example make_fixture -- /tmp/fixture.zim
//! ```

use std::path::PathBuf;

use ferret_zim::{Writer, ns};

fn main() {
    let out = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "/tmp/ferret-fixture.zim".to_string()),
    );

    let mut writer = Writer::new();
    writer.add_content(
        ns::CONTENT,
        "index.html",
        "Fixture home",
        "text/html",
        b"<!doctype html><html><head><title>Fixture home</title></head><body><h1>home</h1></body></html>"
            .to_vec(),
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
        b"\x89PNG\r\n\x1a\n".to_vec(),
    );
    writer.add_metadata("Title", "Fixture archive");
    writer.add_metadata("Language", "eng");
    writer.add_metadata("Description", "A fixture written by ferret-zim.");
    writer.add_redirect(ns::WELL_KNOWN, "mainPage", "", ns::CONTENT, "index.html");
    writer.set_main_page(ns::CONTENT, "index.html");

    let bytes = writer.to_bytes().expect("write archive");
    std::fs::write(&out, bytes).expect("write file");
    println!("{}", out.display());
}
