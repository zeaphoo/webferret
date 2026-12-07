//! What sanitisation removes and what it injects.
//!
//! The removal list is a denylist, and a denylist alone is never a proof. The injected
//! Content-Security-Policy is the backstop: if a carrier this build does not know about survives, the
//! saved page still refuses to execute it.

/// Counts of what a rewrite removed. The summary and the security tests read these.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SanitizeReport {
    /// `<script>` elements removed.
    pub scripts: usize,
    /// `on*` attributes removed.
    pub handlers: usize,
    /// `javascript:` attribute values neutralised.
    pub javascript_urls: usize,
    /// `<meta http-equiv="refresh">` elements removed.
    pub meta_refresh: usize,
    /// Offline-dead resource hints removed.
    pub dead_links: usize,
    /// Conditional comments removed.
    pub conditional_comments: usize,
    /// `<base href>` elements removed.
    pub base_hrefs: usize,
    /// Existing CSP metas removed before ours was injected.
    pub old_csp: usize,
    /// A UTF-8 charset declaration inserted into the head.
    pub charset_added: bool,
    /// A charset declaration rewritten to UTF-8.
    pub charset_rewritten: usize,
    /// `<noscript>` elements removed.
    pub noscript_removed: usize,
    /// `<noscript>` elements unwrapped into their parent.
    pub noscript_unwrapped: usize,
    /// The mobile viewport/CSS shim was injected.
    pub mobile_injected: bool,
    /// Known consent/chat/newsletter overlays removed.
    pub overlays_removed: usize,
}

/// The policy every saved page carries.
pub const CSP_POLICY: &str = "default-src 'none'; img-src 'self' data:; \
style-src 'self' 'unsafe-inline'; font-src 'self' data:; media-src 'self'; \
script-src 'none'; object-src 'self'; frame-src 'self'; base-uri 'none'; form-action 'none'";

/// The meta tag that carries [`CSP_POLICY`].
#[must_use]
pub fn csp_meta() -> String {
    format!("<meta http-equiv=\"Content-Security-Policy\" content=\"{CSP_POLICY}\">")
}

/// Whether a comment is a downlevel-IE conditional comment, which can smuggle markup past an
/// element-only walk.
#[must_use]
pub fn is_conditional_comment(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("[if") || lower.contains("[endif") || lower.contains("<![endif")
}

/// Whether a `rel` token list names a resource worth downloading.
#[must_use]
pub fn link_rel_downloadable(rel: &str) -> bool {
    rel.split_whitespace().any(|token| {
        matches!(
            token.to_ascii_lowercase().as_str(),
            "stylesheet"
                | "icon"
                | "apple-touch-icon"
                | "apple-touch-icon-precomposed"
                | "mask-icon"
                | "manifest"
                | "preload"
                | "prefetch"
        )
    })
}

/// Whether a `<link>` is dead offline: preconnect, dns-prefetch, modulepreload, or a preload that
/// targets a script.
#[must_use]
pub fn is_dead_link(rel: &str, as_value: Option<&str>, href: Option<&str>) -> bool {
    let rel_tokens: Vec<String> = rel
        .split_whitespace()
        .map(|token| token.to_ascii_lowercase())
        .collect();
    if rel_tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "preconnect" | "dns-prefetch" | "modulepreload"
        )
    }) {
        return true;
    }
    if rel_tokens
        .iter()
        .any(|token| token == "preload" || token == "prefetch")
    {
        if as_value.is_some_and(|value| value.eq_ignore_ascii_case("script")) {
            return true;
        }
        if href.is_some_and(|href| {
            let name = url::Url::parse(href)
                .ok()
                .and_then(|url| {
                    url.path()
                        .rsplit('/')
                        .next()
                        .map(|name| name.to_ascii_lowercase())
                })
                .unwrap_or_else(|| href.to_ascii_lowercase());
            name.ends_with(".js")
        }) {
            return true;
        }
    }
    false
}

/// Whether an attribute value is a `javascript:` URL.
#[must_use]
pub fn is_javascript_url(value: &str) -> bool {
    value
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("javascript:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conditional_comment_is_recognised() {
        assert!(is_conditional_comment(
            "[if lt IE 9]><script></script><![endif]"
        ));
        assert!(!is_conditional_comment(" a normal comment "));
    }

    #[test]
    fn the_downloadable_rels_are_the_expected_tokens() {
        assert!(link_rel_downloadable("stylesheet"));
        assert!(link_rel_downloadable("shortcut icon"));
        assert!(link_rel_downloadable("preload stylesheet"));
        assert!(!link_rel_downloadable("alternate"));
    }

    #[test]
    fn a_script_preload_is_dead() {
        assert!(is_dead_link("preload", Some("script"), None));
        assert!(is_dead_link("prefetch", None, Some("/app.js")));
        assert!(!is_dead_link("preload", Some("font"), Some("/f.woff2")));
        assert!(is_dead_link("preconnect", None, Some("https://cdn")));
    }

    #[test]
    fn javascript_urls_are_recognised_case_insensitively() {
        assert!(is_javascript_url(" JavaScript:void(0)"));
        assert!(!is_javascript_url("https://example.com"));
    }
}
