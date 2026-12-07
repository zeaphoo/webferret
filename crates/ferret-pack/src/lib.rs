//! Offline packaging and serving for a webferret mirror.
//!
//! [`pack`] walks a mirror and writes one ZIM; [`serve`] answers requests from an archive or a
//! directory; [`open`] binds a loopback listener, prints its URL, and optionally launches a browser.
//! The format itself lives in `ferret-zim`; this crate knows files, MIME types and HTTP.

#![forbid(unsafe_code)]

pub mod binary;
pub mod icon;
pub mod index;
pub mod mime;
pub mod open;
pub mod pack;
pub mod serve;

pub use binary::{
    BinaryError, BinaryOptions, assemble, build as build_binary, embedded, embedded_from,
};
pub use icon::{Icon, encode_png as encode_icon_png, favicon48, find as find_icon};
pub use index::{
    BuiltIndex, ENTRY_MIME as INDEX_MIME, ENTRY_PATH as INDEX_PATH, IndexError, IndexHandle,
    SearchHit, build as build_index, open as open_index,
};
pub use open::{OpenError, Target};
pub use pack::{
    PackError, PackOptions, PackOutcome, PackStats, default_output, pack, pack_bytes,
    resolve_mirror,
};
pub use serve::{Response, archive_response, directory_response};
