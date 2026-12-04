//! The fast tier must not be able to read a page.
//!
//! `search/orchestration` says a fast-tier search reaches no page. A test asserting
//! `fetch_time_ms == 0` proves the current code path; this test proves the stronger
//! property — that the code path cannot be changed without also editing the
//! manifest, which is where a reviewer will see it.

use std::path::PathBuf;

#[test]
fn ferret_search_does_not_depend_on_ferret_fetch() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let raw = std::fs::read_to_string(&manifest).expect("read Cargo.toml");

    // Comments are stripped so a mention of the crate in a doc comment does not
    // trip the check.
    let code: String = raw
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");

    assert!(
        !code.contains("ferret-fetch"),
        "ferret-search must not depend on ferret-fetch: reading pages is a different \
         tier with its own budget, and a dependency edge is the only enforceable way \
         to say so"
    );
}

#[test]
fn ferret_search_does_not_depend_on_the_mcp_or_cli_layer() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let raw = std::fs::read_to_string(&manifest).expect("read Cargo.toml");
    let code: String = raw
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");

    for forbidden in ["ferret-mcp", "ferret-cli"] {
        assert!(
            !code.contains(forbidden),
            "the search layer must stay below the surfaces; `{forbidden}` found in its manifest"
        );
    }
}
