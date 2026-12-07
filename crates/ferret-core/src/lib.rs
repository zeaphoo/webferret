//! `ferret-core` — the wire contract for webferret.
//!
//! This crate owns the only thing a caller can depend on: the shape of the JSON
//! that crosses the boundary. It is derived from a capture of the reference
//! implementation (see `docs/protocol.md`), not designed, so it has no
//! freedom to be nicer than what already exists.
//!
//! Three modules matter:
//!
//! - [`types`] — the successful payload of every tool, mirroring
//!   `docs/protocol.md`. Conditional fields are `Option<T>` plus
//!   `skip_serializing_if`, because the capture shows absent keys, never `null`.
//! - [`enums`] — the closed value sets from `docs/protocol.md`.
//! - [`error`] — one internal failure type and the two projections the reference
//!   actually ships: a prose `error` over the CLI, a machine code plus
//!   `error_reason` over MCP.
//! - [`vector`] — cosine and the `f32` blob encoding the local embedding table uses.
//!
//! # Invariants
//!
//! Derived from `openspec/specs/core/response-contract` (originally the
//! `establish-contracts` change):
//!
//! - A field at 100% presence is always present. A field below it is present
//!   exactly when its trigger holds, and **absent** otherwise — not `null`.
//! - Closed value sets admit only the observed values. Adding one needs a spec
//!   delta.
//! - A machine failure and a page failure never share a code.

pub mod enums;
pub mod error;
pub mod surface;
pub mod text;
pub mod tokens;
pub mod tristate;
pub mod types;
pub mod vector;

pub use enums::*;
pub use error::*;
pub use surface::*;
pub use tristate::*;
pub use types::*;
