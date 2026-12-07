//! Clone a live site into a script-free mirror.
//!
//! The crate is split along the contracts that make a clone safe and reproducible: the URL ↔ path
//! map, the HTML rewrite and sanitisation, the asset policy, the resume frontier, and the crawl loop
//! that ties them together.

#![forbid(unsafe_code)]

pub mod asset;
pub mod cloner;
pub mod consent;
pub mod frontier;
pub mod render;
pub mod rewrite;
pub mod sanitize;
pub mod sitemap;
pub mod urlmap;

pub use asset::{
    AssetBytes, AssetDownloader, AssetError, AssetPolicy, DEFAULT_SKIP_EXTENSIONS, SkipReason,
};
pub use cloner::{CloneConfig, CloneError, CloneResult, CloneStats, Cloner, Failure};
pub use frontier::{AssetItem, Frontier, PageItem, PendingItem, StateError};
pub use render::{
    BrowserPageSource, FixturePageSource, HttpPageSource, PageError, PageSource, RenderedPage,
    fixture_map,
};
pub use rewrite::{
    ReferenceKind, RewriteError, RewriteOptions, RewriteOutcome, Sink, rewrite, rewrite_stylesheet,
};
pub use sanitize::{CSP_POLICY, SanitizeReport};
pub use sitemap::{
    SitemapDoc, collect as collect_sitemaps, parse as parse_sitemap, seeds as sitemap_seeds,
};
pub use urlmap::{DEFAULT_RESERVED, Scope, UrlMap, UrlMapError};
