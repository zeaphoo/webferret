//! Per-tool payload modules.
//!
//! Each tool gets its own module, and the two are **not** glob-merged, because
//! the capture proved the same path can hold different types in different tools:
//! `fetch.images[]` is a `Vec<String>` of asset URLs while `search.images[]` is a
//! `Vec<ImageItem>` of engine hits. `evidence[]` and `source_span` happen to have
//! the same shape in both today, but that is a coincidence to be discovered by a
//! fixture, not an invariant to encode in a shared type.
//!
//! Only the two root payloads are re-exported at the top level. Reach into
//! [`search`] or [`fetch`] for their nested types.

mod defaults;
pub mod fetch;
pub mod handwritten;
pub mod search;

pub use handwritten::*;

pub use fetch::FetchOutput;
pub use search::SearchOutput;
