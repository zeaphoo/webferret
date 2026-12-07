//! Asset policy and downloader.
//!
//! The policy is a pure predicate decided from the URL before any bytes move, so a page can keep the
//! live URL of a refused asset without waiting. The downloader enforces the size cap and retries only
//! the statuses that are worth retrying; a 404 is an answer, not a hiccup.

use std::collections::BTreeSet;
use std::time::Duration;

use bytes::Bytes;
use ferret_http::{HttpClient, HttpError};
use url::Url;

use crate::rewrite::{ReferenceKind, rewrite_stylesheet};
use crate::urlmap::UrlMap;

/// Video, installers, archives and PDFs that rarely matter for reading a site and often dominate its
/// size. Page assets (images, fonts, stylesheets) are deliberately absent.
pub const DEFAULT_SKIP_EXTENSIONS: &[&str] = &[
    ".mp4",
    ".m4v",
    ".mov",
    ".avi",
    ".mkv",
    ".webm",
    ".flv",
    ".wmv",
    ".m3u8",
    ".ts",
    ".mp3",
    ".wav",
    ".flac",
    ".aac",
    ".ogg",
    ".oga",
    ".dmg",
    ".pkg",
    ".exe",
    ".msi",
    ".deb",
    ".rpm",
    ".appimage",
    ".iso",
    ".zip",
    ".tar",
    ".gz",
    ".tgz",
    ".bz2",
    ".xz",
    ".7z",
    ".rar",
    ".pdf",
];

/// Whether an asset is localised or left on the live web.
#[derive(Debug, Clone)]
pub struct AssetPolicy {
    /// Localise only assets on the seed's registrable domain.
    pub same_domain_only: bool,
    /// Skip the default bulk-media/installer/archive extensions.
    pub skip_bulk: bool,
    /// Additional extensions to leave remote, lowercased with a leading dot.
    pub skip_extensions: BTreeSet<String>,
    /// Per-asset byte cap.
    pub max_bytes: u64,
}

impl Default for AssetPolicy {
    fn default() -> Self {
        Self {
            same_domain_only: true,
            skip_bulk: true,
            skip_extensions: BTreeSet::new(),
            max_bytes: 25 * 1024 * 1024,
        }
    }
}

impl AssetPolicy {
    /// Would this URL be downloaded and localised?
    #[must_use]
    pub fn want(&self, url: &Url, map: &UrlMap) -> bool {
        self.reason(url, map).is_none()
    }

    /// Why the policy refuses a URL, or `None` when it wants it.
    #[must_use]
    pub fn reason(&self, url: &Url, map: &UrlMap) -> Option<SkipReason> {
        if !matches!(url.scheme(), "http" | "https") {
            return Some(SkipReason::Scheme);
        }
        if self.same_domain_only && !map.same_registrable_domain(url) {
            return Some(SkipReason::Domain);
        }
        let extension = extension(url);
        if self.skip_bulk
            && DEFAULT_SKIP_EXTENSIONS
                .iter()
                .any(|candidate| *candidate == extension)
        {
            return Some(SkipReason::Extension);
        }
        if self.skip_extensions.contains(&extension) {
            return Some(SkipReason::Extension);
        }
        None
    }
}

/// The policy's refusal reason, for the summary and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// Not an http(s) URL.
    Scheme,
    /// A host outside the seed's registrable domain.
    Domain,
    /// A bulk-media, installer, archive or explicitly skipped extension.
    Extension,
}

impl SkipReason {
    /// A short label for the log.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Scheme => "scheme",
            Self::Domain => "domain",
            Self::Extension => "extension",
        }
    }
}

/// A downloaded asset.
#[derive(Debug, Clone)]
pub struct AssetBytes {
    /// Body bytes.
    pub body: Bytes,
    /// The response's content type with parameters stripped, when present.
    pub content_type: Option<String>,
    /// Whether the body is a stylesheet and should be rewritten.
    pub is_css: bool,
}

/// Why an asset could not be downloaded.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    /// The asset exceeded the byte cap. Nothing was written.
    #[error("asset is over the {0}-byte cap")]
    TooLarge(u64),
    /// The origin answered a status the policy does not retry.
    #[error("HTTP {0}")]
    Status(u16),
    /// The transport failed after every attempt.
    #[error("{0}")]
    Http(String),
    /// The request was cancelled.
    #[error("cancelled")]
    Cancelled,
}

/// Fetches assets through the shared HTTP client.
#[derive(Debug, Clone)]
pub struct AssetDownloader {
    http: HttpClient,
    policy: AssetPolicy,
    retries: u8,
}

impl AssetDownloader {
    /// Build a downloader. `retries` counts extra attempts after the first.
    #[must_use]
    pub fn new(http: HttpClient, policy: AssetPolicy, retries: u8) -> Self {
        Self {
            http,
            policy,
            retries,
        }
    }

    /// The policy this downloader enforces.
    #[must_use]
    pub fn policy(&self) -> &AssetPolicy {
        &self.policy
    }

    /// Download one asset, sending `referer` when it is not empty.
    pub async fn fetch(&self, url: &Url, referer: Option<&Url>) -> Result<AssetBytes, AssetError> {
        let cap = usize::try_from(self.policy.max_bytes).unwrap_or(usize::MAX);
        let mut last = None;
        for attempt in 0..=self.retries {
            if attempt > 0 {
                tokio::time::sleep(backoff(attempt)).await;
            }
            let mut headers: Vec<(&str, &str)> = vec![("Accept", "*/*")];
            let referer_value;
            if let Some(referer) = referer {
                referer_value = referer.to_string();
                headers.push(("Referer", referer_value.as_str()));
            }

            match self.http.get_with_cap(url.as_str(), &headers, cap).await {
                Err(HttpError::TooLarge { .. }) => {
                    return Err(AssetError::TooLarge(self.policy.max_bytes));
                }
                Err(HttpError::Timeout { .. })
                | Err(HttpError::Request { .. })
                | Err(HttpError::Body { .. }) => {
                    last = Some(AssetError::Http("transport failure".to_string()));
                    continue;
                }
                Err(error) => return Err(AssetError::Http(error.to_string())),
                Ok(response) => {
                    if !(200..300).contains(&response.status) {
                        let error = AssetError::Status(response.status);
                        if transient(response.status) && attempt < self.retries {
                            last = Some(error);
                            continue;
                        }
                        return Err(error);
                    }
                    if response.truncated {
                        return Err(AssetError::TooLarge(self.policy.max_bytes));
                    }
                    let is_css = response
                        .content_type
                        .as_deref()
                        .is_some_and(|value| value.contains("text/css"))
                        || extension(url) == ".css";
                    return Ok(AssetBytes {
                        body: response.body,
                        content_type: response.content_type,
                        is_css,
                    });
                }
            }
        }
        Err(last.unwrap_or_else(|| AssetError::Http("no attempt was made".to_string())))
    }

    /// Rewrite a downloaded stylesheet's references and return the new bytes plus the URLs it named.
    pub fn rewrite_css(&self, css: &str, stylesheet_url: &Url, map: &UrlMap) -> (String, Vec<Url>) {
        let mut discovered = Vec::new();
        let rewritten = rewrite_stylesheet(css, stylesheet_url, |url, kind| {
            discovered.push(url.clone());
            if kind == ReferenceKind::Asset && self.policy.want(url, map) {
                map.asset_path(url)
                    .ok()
                    .map(|path| format!("/{}", path.display()))
            } else {
                Some(url.to_string())
            }
        });
        (rewritten, discovered)
    }
}

fn transient(status: u16) -> bool {
    matches!(status, 403 | 408 | 425 | 429) || status >= 500
}

fn backoff(attempt: u8) -> Duration {
    let millis = 500u64.saturating_mul(1u64 << u32::from(attempt.saturating_sub(1).min(4)));
    Duration::from_millis(millis.min(5_000))
}

fn extension(url: &Url) -> String {
    let last = url
        .path()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    match last.rsplit_once('.') {
        Some((_, extension)) => format!(".{}", extension.to_ascii_lowercase()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::urlmap::Scope;

    fn map() -> UrlMap {
        UrlMap::new(
            UrlMap::parse_seed("https://example.com/").expect("seed"),
            "_ferret",
            Scope::default(),
        )
    }

    #[test]
    fn a_third_party_image_is_left_remote() {
        let policy = AssetPolicy::default();
        let url = Url::parse("https://cdn.example.net/logo.png").expect("url");
        assert_eq!(policy.reason(&url, &map()), Some(SkipReason::Domain));
    }

    #[test]
    fn a_pdf_is_not_downloaded() {
        let policy = AssetPolicy::default();
        let url = Url::parse("https://example.com/manual.pdf").expect("url");
        assert_eq!(policy.reason(&url, &map()), Some(SkipReason::Extension));
    }

    #[test]
    fn keep_media_allows_the_pdf() {
        let policy = AssetPolicy {
            skip_bulk: false,
            ..AssetPolicy::default()
        };
        let url = Url::parse("https://example.com/manual.pdf").expect("url");
        assert!(policy.want(&url, &map()));
    }

    #[test]
    fn an_explicit_skip_still_applies() {
        let policy = AssetPolicy {
            skip_bulk: false,
            skip_extensions: [".svg".to_string()].into_iter().collect(),
            ..AssetPolicy::default()
        };
        let url = Url::parse("https://example.com/icon.svg").expect("url");
        assert_eq!(policy.reason(&url, &map()), Some(SkipReason::Extension));
    }

    #[test]
    fn a_same_domain_image_is_wanted() {
        let policy = AssetPolicy::default();
        let url = Url::parse("https://images.example.com/logo.png").expect("url");
        assert!(policy.want(&url, &map()));
    }

    #[test]
    fn the_retry_classification_is_not_every_error() {
        assert!(transient(403));
        assert!(transient(429));
        assert!(transient(500));
        assert!(!transient(404));
        assert!(!transient(401));
    }

    #[test]
    fn the_backoff_is_bounded() {
        assert_eq!(backoff(1), Duration::from_millis(500));
        assert_eq!(backoff(2), Duration::from_millis(1_000));
        assert!(backoff(10) <= Duration::from_millis(5_000));
    }
}
