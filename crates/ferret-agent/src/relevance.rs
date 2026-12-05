//! What URLs the executor is allowed to queue.
//!
//! Transcribed from the reference's `agent/relevance.ts`. Two rules, both of which exist because
//! a search engine will happily hand back something that cannot be a source:
//!
//! * **A redirector is not a page.** `duckduckgo.com/l/?uddg=…` and `r.jina.ai/<url>` are wrappers
//!   around somewhere else; fetching one reads a redirect notice and cites the wrapper.
//! * **A blocklist is a decision about a corpus, not a claim about a site.** The reference's list
//!   is short and specific — hosts that answer English technical queries with scraped,
//!   machine-translated restatements. It is kept verbatim, including its odd members, because a
//!   list someone tuned by hand is not improved by a second opinion.

/// Hosts whose answers are restatements of other people's work, mostly machine-translated.
const BLOCKLIST: &[&str] = &[
    "elitepvpers.com",
    "zhihu.com",
    "baidu.com",
    "zhidao.baidu.com",
    "jingyan.baidu.com",
    "wenku.baidu.com",
    "tieba.baidu.com",
];

/// Hosts that wrap another URL. `duckduckgo.com` is only a wrapper on `/l/` paths — its
/// ordinary result pages are pages.
const REDIRECT_HOSTS: &[&str] = &["duckduckgo.com", "r.jina.ai"];

/// Why a candidate was dropped. Machine-readable, because a caller keys on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcludeReason {
    InvalidUrl,
    BlocklistedDomain,
}

impl ExcludeReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidUrl => "invalid_url",
            Self::BlocklistedDomain => "blocklisted_domain",
        }
    }
}

/// A candidate URL that was dropped, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct ExcludedUrl {
    pub url: String,
    pub reason: ExcludeReason,
}

/// True when this URL could be a source at all.
pub fn is_valid_candidate_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    if REDIRECT_HOSTS.contains(&host.as_str()) {
        return match host.as_str() {
            // A `/l/` path is DuckDuckGo's redirect wrapper; everything else on the host is a
            // page (a search page, which is a different problem, but not this one).
            "duckduckgo.com" => !parsed.path().starts_with("/l/"),
            _ => false,
        };
    }
    true
}

/// True when the URL's host is on the blocklist, or under a blocklisted host.
///
/// A string that does not parse is treated as blocklisted: the caller's next step is to fetch
/// it, and an unparseable URL would fail there anyway.
pub fn is_blocklisted_domain(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return true;
    };
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return true;
    };
    BLOCKLIST
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// Drop the candidates that cannot be sources, keeping the reason for each.
pub fn pre_filter_candidates(urls: Vec<String>) -> (Vec<String>, Vec<ExcludedUrl>) {
    let mut kept = Vec::new();
    let mut excluded = Vec::new();
    for url in urls {
        if !is_valid_candidate_url(&url) {
            excluded.push(ExcludedUrl {
                url,
                reason: ExcludeReason::InvalidUrl,
            });
            continue;
        }
        if is_blocklisted_domain(&url) {
            excluded.push(ExcludedUrl {
                url,
                reason: ExcludeReason::BlocklistedDomain,
            });
            continue;
        }
        kept.push(url);
    }
    (kept, excluded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duckduckgo_redirect_is_not_a_page_but_a_duckduckgo_search_page_is() {
        assert!(!is_valid_candidate_url(
            "https://duckduckgo.com/l/?uddg=https%3A%2F%2Fx"
        ));
        assert!(is_valid_candidate_url(
            "https://duckduckgo.com/html/?q=rust"
        ));
    }

    #[test]
    fn a_jina_reader_wrapper_is_not_a_page() {
        assert!(!is_valid_candidate_url(
            "https://r.jina.ai/https://example.com"
        ));
        assert!(is_valid_candidate_url("https://example.com/article"));
    }

    #[test]
    fn a_non_http_scheme_is_not_a_source() {
        assert!(!is_valid_candidate_url("ftp://example.com/x"));
        assert!(!is_valid_candidate_url("mailto:someone@example.com"));
        assert!(!is_valid_candidate_url("not a url"));
    }

    #[test]
    fn a_blocklisted_host_and_its_subdomains_are_dropped() {
        assert!(is_blocklisted_domain("https://zhihu.com/question/1"));
        assert!(is_blocklisted_domain("https://www.zhihu.com/question/1"));
        assert!(is_blocklisted_domain("https://zhidao.baidu.com/question/1"));
        // A host that merely ends in the same letters is not a subdomain.
        assert!(!is_blocklisted_domain("https://notzhihu.com/x"));
    }

    #[test]
    fn the_prefilter_says_which_rule_dropped_each_candidate() {
        let (kept, excluded) = pre_filter_candidates(vec![
            "https://example.com/a".to_string(),
            "not a url".to_string(),
            "https://baidu.com/s?wd=x".to_string(),
        ]);
        assert_eq!(kept, vec!["https://example.com/a".to_string()]);
        assert_eq!(excluded.len(), 2);
        assert_eq!(excluded[0].reason, ExcludeReason::InvalidUrl);
        assert_eq!(excluded[1].reason, ExcludeReason::BlocklistedDomain);
    }
}
