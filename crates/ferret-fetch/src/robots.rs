//! `robots.txt`.
//!
//! A crawler that ignores `robots.txt` is not an incomplete crawler, it is a rude one, so this is not
//! deferrable the way sitemaps are. `docs/spec/robots.md` is the written form.
//!
//! Three rules matter and all three are kept from the reference:
//!
//! - **Only `User-agent: *` groups are honoured.** A site that lists `Disallow: /` under a named agent
//!   and nothing under `*` is crawled. "Improving" that would make the two implementations disagree
//!   about which pages exist, which produces two different crawls.
//! - The **longest** matching prefix wins, and `Allow` wins a tie.
//! - `Crawl-delay` is a value to read, not a permission to check.
//!
//! What is *not* implemented is wildcard patterns (`*`, `$`) — they are compared as literal characters.
//! That is also the reference's behaviour, and it is stated here rather than left to be discovered,
//! because the direction of the error is "a page that should have been skipped is crawled".

/// One parsed rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub allow: bool,
    pub path: String,
}

impl Rule {
    /// Longer wins; equal length means `Allow`.
    fn beats(&self, other: &Rule) -> bool {
        self.path.len() > other.path.len() || (self.path.len() == other.path.len() && self.allow)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Robots {
    rules: Vec<Rule>,
    crawl_delay_seconds: Option<f64>,
    sitemaps: Vec<String>,
}

impl Robots {
    /// Parse a document. Anything unrecognised is ignored rather than fatal: a malformed
    /// `robots.txt` must not stop a crawl.
    pub fn parse(text: &str) -> Self {
        let mut robots = Self::default();
        let mut in_our_group = false;

        for line in text.lines() {
            // A directive is `name: value`. A line without a colon is not a directive.
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();

            match name.as_str() {
                // A `User-agent` line starts a group, and consecutive ones share it, so
                // `User-agent: Googlebot` above `User-agent: *` makes the following directives ours.
                "user-agent" => in_our_group = value == "*",
                "disallow" | "allow" if in_our_group => {
                    if !value.is_empty() {
                        robots.rules.push(Rule {
                            allow: name == "allow",
                            path: value.to_string(),
                        });
                    }
                }
                "crawl-delay" if in_our_group => {
                    if let Ok(seconds) = value.parse::<f64>() {
                        robots.crawl_delay_seconds = Some(seconds);
                    }
                }
                // A sitemap is a global hint, not a group directive: it is commonly written outside
                // any `User-agent` block, and the file format defines it as applying to the host.
                "sitemap" if !value.is_empty() => {
                    robots.sitemaps.push(value.to_string());
                }
                _ => {}
            }
        }
        robots
    }

    /// May this path be fetched?
    pub fn is_allowed(&self, path: &str) -> bool {
        self.rules
            .iter()
            .filter(|rule| path.starts_with(&rule.path))
            .fold(None::<&Rule>, |best, rule| match best {
                Some(current) if !rule.beats(current) => Some(current),
                _ => Some(rule),
            })
            .is_none_or(|rule| rule.allow)
    }

    pub fn crawl_delay(&self) -> Option<f64> {
        self.crawl_delay_seconds
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Sitemap URLs advertised by the file, in document order.
    pub fn sitemaps(&self) -> &[String] {
        &self.sitemaps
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

    /// The rule that needs the length comparison: a longer `Allow` rescues a path inside a shorter
    /// `Disallow`.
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
    fn sitemaps_are_collected_from_anywhere_in_the_file() {
        let robots = Robots::parse(
            "Sitemap: https://example.com/sitemap.xml\nUser-agent: *\nSitemap: https://example.com/news.xml\n",
        );
        assert_eq!(
            robots.sitemaps(),
            [
                "https://example.com/sitemap.xml".to_string(),
                "https://example.com/news.xml".to_string()
            ]
        );
    }

    #[test]
    fn a_named_agent_block_is_not_ours() {
        let robots = Robots::parse("User-agent: SomeBot\nDisallow: /\n");
        assert!(robots.is_allowed("/anything"));
    }

    #[test]
    fn consecutive_agent_lines_share_one_group() {
        let robots = Robots::parse("User-agent: Googlebot\nUser-agent: *\nDisallow: /private\n");
        assert!(!robots.is_allowed("/private/x"));
    }

    #[test]
    fn a_group_change_ends_the_previous_one() {
        let robots =
            Robots::parse("User-agent: *\nDisallow: /a\nUser-agent: SomeBot\nDisallow: /b\n");
        assert!(!robots.is_allowed("/a/x"), "our group's rule holds");
        assert!(robots.is_allowed("/b/x"), "another group's rule does not");
    }

    #[test]
    fn an_empty_disallow_means_everything_is_allowed() {
        let robots = Robots::parse("User-agent: *\nDisallow:\n");
        assert!(robots.rules().is_empty());
        assert!(robots.is_allowed("/anything"));
    }

    #[test]
    fn a_directive_may_have_space_around_the_colon_and_any_case() {
        let robots = Robots::parse("user-agent: *\nDISALLOW : /private\n");
        assert!(!robots.is_allowed("/private/x"));
    }

    #[test]
    fn crawl_delay_is_read() {
        let robots = Robots::parse("User-agent: *\nCrawl-delay: 2.5\nDisallow: /x\n");
        assert_eq!(robots.crawl_delay(), Some(2.5));
    }

    #[test]
    fn a_wildcard_pattern_is_compared_literally() {
        // The documented limitation: `/*.pdf$` matches no path, because `*` and `$` are literal here.
        let robots = Robots::parse("User-agent: *\nDisallow: /*.pdf$\n");
        assert!(robots.is_allowed("/paper.pdf"));
        assert_eq!(robots.rules()[0].path, "/*.pdf$");
    }

    #[test]
    fn a_nonsense_document_is_harmless() {
        let robots = Robots::parse("nonsense\n\n\t:::\n");
        assert!(robots.is_allowed("/anything"));
        assert!(robots.crawl_delay().is_none());
        assert!(robots.rules().is_empty());
    }
}
