//! Built-in engine adapters.
//!
//! One module per engine. Each adapter parses the minimal HTML it needs with CSS
//! selectors, and maps every non-success outcome onto a [`crate::engine::EngineFailure`].
//! Nothing here retries, paces or scores — that is the orchestrator's job.

pub mod bing;
mod duckduckgo;
mod wikipedia;

pub use bing::{BingEngine, WARMUP as BING_WARMUP};
pub use duckduckgo::{DuckDuckGoEngine, WARMUP as DUCKDUCKGO_WARMUP};
pub use wikipedia::WikipediaEngine;

/// True when an HTML body is a captcha / bot-check interstitial rather than a
/// result page.
///
/// Shared by adapters because the markers are not engine-specific, and because a
/// captcha that parses as zero results makes a blocked pool look healthy — the
/// failure mode this function exists to prevent.
pub fn is_challenge_html(html: &str) -> bool {
    let sample: String = html
        .chars()
        .take(8000)
        .collect::<String>()
        .to_ascii_lowercase();
    sample.contains("select all squares containing")
        || sample.contains("please verify you are a human")
        || sample.contains("please verify you are human")
        || sample.contains("cf-challenge")
        || sample.contains("g-recaptcha")
        || sample.contains("h-captcha")
        || sample.contains("challenges.cloudflare.com")
        || sample.contains("hcaptcha.com")
        || sample.contains("<title>captcha")
}

/// True when an HTML body looks like an unrendered or empty shell with no result
/// container at all. Used only to sharpen an "empty answer" into a warning.
pub fn looks_like_empty_serp(html: &str) -> bool {
    !html.contains("b_algo") && !html.contains("result-link")
}
