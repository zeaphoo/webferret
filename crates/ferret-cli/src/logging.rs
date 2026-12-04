//! Logging setup with one non-negotiable rule: **stdout is never used**.
//!
//! Under `ferret mcp` stdout carries protocol frames. Under `ferret search --json`
//! it carries exactly one JSON document. A log line on stdout breaks both, so the
//! writer is pinned to stderr here rather than left to each call site.

use tracing_subscriber::EnvFilter;

/// Initialise the global subscriber.
///
/// `spec` is a `tracing` env filter; an invalid value falls back to `info` instead
/// of failing startup, because a typo in a log level should not make the tool
/// unusable.
pub fn init(spec: &str) {
    let filter = EnvFilter::try_new(spec).unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .try_init();
}
