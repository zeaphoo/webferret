//! Query intent, erring toward `general`.
//!
//! A misclassification costs a whole engine pool, so the bar for leaving
//! `general` is a strong signal, not a hint. The reference learned this the hard
//! way with a broad "any ALL-CAPS token means an error" rule that caught HTTPS and
//! README; this version requires a shape that cannot be an ordinary word.

use ferret_core::Vertical;

/// Classify a query. `has_date_bound` nudges toward `news`, which is the one
/// contextual signal that is reliable enough to act on.
pub fn classify(query: &str, has_date_bound: bool) -> Vertical {
    let q = query.to_lowercase();

    if has_any(
        &q,
        &[
            "arxiv",
            "preprint",
            "doi:",
            "journal",
            "pubmed",
            "proceedings",
            "citation",
        ],
    ) {
        return Vertical::Papers;
    }
    if has_any(
        &q,
        &[
            "github",
            "stack overflow",
            "stackoverflow",
            "pull request",
            "traceback",
        ],
    ) {
        return Vertical::Code;
    }
    if has_error_token(query) {
        return Vertical::Code;
    }
    if has_any(
        &q,
        &[
            "tutorial",
            "documentation",
            "api reference",
            "mdn",
            "devdocs",
            "getting started",
        ],
    ) {
        return Vertical::Docs;
    }
    if has_date_bound || has_any(&q, &["breaking news", "latest news", "news today"]) {
        return Vertical::News;
    }
    Vertical::General
}

fn has_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

/// A genuinely error-shaped token, not any capitalised acronym.
///
/// Three shapes, all unambiguous:
///
/// 1. an underscore-bearing ALL-CAPS token — `ERR_MODULE_NOT_FOUND`, `HTTP_500`
/// 2. a PascalCase class name ending in `Error` / `Exception` / `Warning`
/// 3. an ALL-CAPS token immediately followed by a standalone number —
///    `SQLSTATE 23505`, `HTTP 404`
///
/// # What is deliberately not detected
///
/// A bare errno such as `EACCES` or `ENOENT` is **not** treated as an error token,
/// even though it is one. There is no pattern that separates `EACCES` from
/// `EAGLE` or `EXCEL` without a dictionary, and a false positive here does not
/// misrank a few results — it reroutes the entire query to the code vertical and
/// suppresses the docs pool. The reference shipped a broader rule and paid for it
/// with `HTTPS` and `README`; a missed errno is the cheaper mistake.
fn has_error_token(query: &str) -> bool {
    let tokens: Vec<&str> = query
        .split(|c: char| c.is_whitespace() || c == ',' || c == ':')
        .filter(|t| !t.is_empty())
        .collect();

    for (i, token) in tokens.iter().enumerate() {
        // 1. underscore-bearing ALL CAPS.
        if token.contains('_')
            && token
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && token.chars().any(|c| c.is_ascii_uppercase())
        {
            return true;
        }

        // 2. PascalCase *Error / *Exception / *Warning.
        for suffix in ["Error", "Exception", "Warning"] {
            if token.len() > suffix.len()
                && token.ends_with(suffix)
                && token.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            {
                return true;
            }
        }

        // 3. ALL CAPS followed by a standalone number.
        if token.len() >= 3
            && token.chars().all(|c| c.is_ascii_uppercase())
            && tokens
                .get(i + 1)
                .is_some_and(|next| next.len() >= 2 && next.chars().all(|c| c.is_ascii_digit()))
        {
            return true;
        }
    }
    false
}

/// Apply a caller override. The caller's vertical always wins, because they know
/// what they asked for and the classifier does not.
pub fn resolve(query: &str, has_date_bound: bool, override_vertical: Option<Vertical>) -> Vertical {
    override_vertical.unwrap_or_else(|| classify(query, has_date_bound))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_queries_stay_general() {
        for q in [
            "rust async runtime",
            "postgres logical replication",
            "kubernetes pod eviction",
            "how does TLS 1.3 handshake work",
            "https certificate renewal",
        ] {
            assert_eq!(classify(q, false), Vertical::General, "query: {q}");
        }
    }

    #[test]
    fn papers_are_detected() {
        assert_eq!(
            classify("attention is all you need arxiv", false),
            Vertical::Papers
        );
    }

    #[test]
    fn code_is_detected_from_hosts_and_shapes() {
        assert_eq!(classify("github actions cache", false), Vertical::Code);
        assert_eq!(
            classify("ERR_MODULE_NOT_FOUND node esm", false),
            Vertical::Code
        );
        assert_eq!(
            classify("TypeError cannot read properties", false),
            Vertical::Code
        );
        assert_eq!(
            classify("SQLSTATE 23505 duplicate key", false),
            Vertical::Code
        );
    }

    #[test]
    fn docs_are_detected() {
        assert_eq!(classify("react useEffect tutorial", false), Vertical::Docs);
    }

    #[test]
    fn a_date_bound_query_is_news() {
        assert_eq!(classify("open source license change", true), Vertical::News);
    }

    #[test]
    fn a_plain_acronym_is_not_an_error_token() {
        // These were the reference's false positives; each must stay general.
        for q in [
            "HTTPS setup",
            "NGINX config",
            "README badge",
            "GRAPHQL schema",
        ] {
            assert_eq!(classify(q, false), Vertical::General, "query: {q}");
        }
    }

    #[test]
    fn the_caller_override_wins() {
        let v = resolve(
            "attention is all you need arxiv",
            false,
            Some(Vertical::Docs),
        );
        assert_eq!(v, Vertical::Docs);
    }

    #[test]
    fn without_an_override_classification_applies() {
        assert_eq!(resolve("arxiv survey", false, None), Vertical::Papers);
    }
}
