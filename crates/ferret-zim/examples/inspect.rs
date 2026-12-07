//! Dump an archive's header, entries and a page lookup.
//!
//! ```sh
//! cargo run -p ferret-zim --example inspect -- /tmp/fixture.zim
//! ```

use std::path::PathBuf;

use ferret_zim::{Reader, ns};

fn main() {
    let path = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "/tmp/ferret-fixture.zim".to_string()),
    );
    let reader = Reader::open(&path).expect("open archive");
    println!("count: {}", reader.count());
    println!("mimes: {:?}", reader.mime_types());
    println!("main: {:?}", reader.main_page_ref());
    for index in 0..reader.count() {
        let entry = reader.entry_at(index).expect("entry");
        if entry.redirect {
            println!(
                "{}/{} -> {}/{}",
                entry.namespace as char,
                entry.url,
                entry.redirect_namespace.expect("target namespace") as char,
                entry.redirect_url.expect("target url")
            );
        } else {
            println!(
                "{}/{} [{}] {} bytes",
                entry.namespace as char,
                entry.url,
                entry.mime_type,
                entry.data.len()
            );
        }
    }
    if let Ok(blob) = reader.get(ns::CONTENT, "index.html") {
        println!("index: {}", String::from_utf8_lossy(&blob.data));
    }
}
