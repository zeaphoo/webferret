//! `robots.txt`, parsed the way the reference parses it.
//!
//! A crawler that ignores robots.txt is not an incomplete crawler, it is a rude one, so
//! this is not deferrable in the way sitemaps are. The precedence rule is the interesting
//! part and it is kept exactly:
//!
//! - only `User-agent: *` blocks are honoured. A site that lists `Disallow: /` under a
//!   named agent and nothing under `*` is crawled. That is the reference's behaviour, kept
//!   because "improving" it would make the two implementations disagree about which pages
//!   exist.
//! - the **longest** matching `Disallow`/`Allow` path wins, and `Allow` wins a tie.
//! - `Crawl-delay` is honoured as a per-host minimum interval. It is the one directive
//!   that, ignored, gets a crawler blocked rather than merely disliked.

/// One parsed rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub allow: bool,
    pub path: String,
}

#[derive(Debug, Clone, Default)]
pub struct Robots {
    rules: Vec<Rule>,
    crawl_delay_seconds: Option<f64>,
}

impl Robots {
    /// Parse a document. Anything unrecognised is ignored rather than fatal: a malformed
    /// robots.txt must not stop a crawl, and the reference does the same.
    pub fn parse(text: &str) -> Self {
        let mut out = Self::default();
        let mut in_wildcard_agent = false;

        for raw_line in text.lines() {
            let line = raw_line.trim();
            let lower = line.to_ascii_lowercase();

            if let Some(rest) = lower.strip_prefix("user-agent:") {
                in_wildcard_agent = rest.trim() == "*";
                continue;
            }
            if !in_wildcard_agent {
                continue;
            }
            if let Some(rest) = lower
                .strip_prefix("disallow:")
                .map(|_| &line["disallow:".len()..])
            {
                let path = rest.trim();
                if !path.is_empty() {
                    out.rules.push(Rule {
                        allow: false,
                        path: path.to_string(),
                    });
                }
                continue;
            }
            if let Some(rest) = lower
                .strip_prefix("allow:")
                .map(|_| &line["allow:".len()..])
            {
                let path = rest.trim();
                if !path.is_empty() {
                    out.rules.push(Rule {
                        allow: true,
                        path: path.to_string(),
                    });
                }
                continue;
            }
            if lower.starts_with("crawl-delay:")
                && let Some(value) = line.split(':').nth(1)
                && let Ok(seconds) = value.trim().parse::<f64>()
            {
                out.crawl_delay_seconds = Some(seconds);
            }
        }
        out
    }

    /// May this path be fetched?
    pub fn is_allowed(&self, path: &str) -> bool {
        let mut best: Option<&Rule> = None;
        for rule in &self.rules {
            if !path.starts_with(&rule.path) {
                continue;
            }
            let better = match best {
                None => true,
                Some(current) => {
                    rule.path.len() > current.path.len()
                        // A tie goes to `Allow`.
                        || (rule.path.len() == current.path.len() && rule.allow)
                }
            };
            if better {
                best = Some(rule);
            }
        }
        best.is_none_or(|rule| rule.allow)
    }

    pub fn crawl_delay(&self) -> Option<f64> {
        self.crawl_delay_seconds
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disallowed_prefix_is_refused() {
        let robots = Robots::parse("User-agent: *\nDisallow: /private\n");
        assert!(!robots.is_allowed("/private/page"));
        assert!(robots.is_allowed("/public/page"));
    }

    /// The rule that needs the length comparison: a longer `Allow` rescues a path inside a
    /// shorter `Disallow`.
    #[test]
    fn the_longest_rule_wins() {
        let robots = Robots::parse("User-agent: *\nDisallow: /docs\nAllow: /docs/public\n");
        assert!(!robots.is_allowed("/docs/private"));
        assert!(robots.is_allowed("/docs/public/x"));
    }

    #[test]
    fn allow_wins_a_tie() {
        let robots = Robots::parse("User-agent: *\nDisallow: /a\nAllow: /a\n");
        assert!(robots.is_allowed("/a/b"));
    }

    /// Only the wildcard block counts — the reference's behaviour, kept on purpose.
    #[test]
    fn a_named_agent_block_is_not_ours() {
        let robots = Robots::parse("User-agent: SomeBot\nDisallow: /\n");
        assert!(robots.is_allowed("/anything"));
    }

    #[test]
    fn an_empty_disallow_means_everything_is_allowed() {
        let robots = Robots::parse("User-agent: *\nDisallow:\n");
        assert!(robots.rules().is_empty());
        assert!(robots.is_allowed("/anything"));
    }

    #[test]
    fn crawl_delay_is_read() {
        let robots = Robots::parse("User-agent: *\nCrawl-delay: 2.5\nDisallow: /x\n");
        assert_eq!(robots.crawl_delay(), Some(2.5));
    }

    #[test]
    fn a_nonsense_document_is_harmless() {
        let robots = Robots::parse("nonsense\n\n\t:::\n");
        assert!(robots.is_allowed("/anything"));
        assert!(robots.crawl_delay().is_none());
    }
}
