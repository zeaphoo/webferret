//! Per-tool payload modules.
//!
//! Each tool gets its own module, and the two are **not** glob-merged, because
//! the capture proved the same path can hold different types in different tools:
//! `fetch.images[]` is a `Vec<String>` of asset URLs while `search.images[]` is a
//! `Vec<ImageItem>` of engine hits. `evidence[]` and `source_span` happen to have
//! the same shape in both today, but that is a coincidence to be discovered by a
//! fixture, not an invariant to encode in a shared type.
//!
//! Only the root payloads are re-exported at the top level. Reach into
//! [`search`], [`fetch`] or [`extract`] for their nested types.

pub mod agent;
pub mod cache;
pub mod crawl;
mod defaults;
pub mod diff;
pub mod extract;
pub mod fetch;
pub mod find_similar;
pub mod handwritten;
pub mod research;
pub mod search;
pub mod watch;

pub use handwritten::*;

pub use agent::AgentOutput;
pub use cache::CacheOutput;
pub use crawl::CrawlOutput;
pub use diff::DiffOutput;
pub use extract::ExtractOutput;
pub use fetch::FetchOutput;
pub use find_similar::FindSimilarOutput;
pub use research::ResearchOutput;
pub use search::SearchOutput;
pub use watch::{WatchJob, WatchOutput};
