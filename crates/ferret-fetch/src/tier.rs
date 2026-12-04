//! The tier ladder and its escalation rule.
//!
//! A ladder, not a chain of `if`s: the router evaluates the cheapest applicable
//! rung, observes the result, and asks this module what to do next. That keeps the
//! *policy* (when is escalation justified) separate from the *mechanism* (how to
//! fetch), which is what lets later rungs be added without re-deciding policy.
//!
//! In this change only [`Tier::Http`] is implemented. `Tls` and `Browser` are
//! declared so the vocabulary exists before the behaviour does — a caller sees
//! `browser_unavailable`, not a missing feature.

use serde::{Deserialize, Serialize};

/// A rung of the ladder, cheapest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Tier {
    /// Vanilla HTTP.
    Http,
    /// TLS/JA3/JA4 fingerprint impersonation. Landed in `m1`.
    Tls,
    /// A real browser via CDP. Landed in `m1`.
    Browser,
}

impl Tier {
    pub const fn name(self) -> &'static str {
        match self {
            Tier::Http => "http",
            Tier::Tls => "tls-impersonation",
            Tier::Browser => "browser",
        }
    }

    /// The next rung up, if any.
    pub const fn next(self) -> Option<Tier> {
        match self {
            Tier::Http => Some(Tier::Tls),
            Tier::Tls => Some(Tier::Browser),
            Tier::Browser => None,
        }
    }
}

/// What was observed about a response.
///
/// Deliberately about *evidence*, never about the hostname. A "sites that usually
/// need a browser" list is a guess that ages badly and hides the reason a page
/// failed; an observed signal can be reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signal {
    /// A body that looks like content.
    Ordinary,
    /// An anti-bot interstitial.
    Challenge,
    /// A body with a document shell but no content — needs rendering.
    Shell,
    /// The origin answered with an error status.
    ErrorStatus(u16),
    /// The caller asked for rendering explicitly.
    CallerForcedRender,
    /// A non-HTML body that the HTTP rung can already serve (PDF, plain text).
    NotHtml,
}

/// What the router should do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// Return this rung's result to the caller.
    Serve,
    /// Try a higher rung.
    Escalate(Tier),
}

/// Decide the next step.
///
/// The rule that matters: `Ordinary` and `NotHtml` are terminal at any rung, so an
/// escalation never re-fetches something that already worked. Everything else
/// climbs, unless the ladder is exhausted — in which case the caller gets a failure
/// that names what was observed, not a challenge page dressed as content.
pub fn decide(tier: Tier, signal: &Signal) -> Next {
    match signal {
        Signal::Ordinary | Signal::NotHtml => Next::Serve,
        Signal::Challenge | Signal::Shell | Signal::ErrorStatus(_) | Signal::CallerForcedRender => {
            match tier.next() {
                Some(higher) => Next::Escalate(higher),
                None => Next::Serve,
            }
        }
    }
}

/// Which rung to start at.
///
/// A caller-forced render skips the cheap rungs entirely: making two doomed
/// requests before doing what was asked is not thoroughness.
pub fn starting_tier(render_requested: bool) -> Tier {
    if render_requested {
        Tier::Browser
    } else {
        Tier::Http
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_body_is_served_from_the_cheapest_rung() {
        assert_eq!(decide(Tier::Http, &Signal::Ordinary), Next::Serve);
    }

    #[test]
    fn a_challenge_escalates_one_rung_at_a_time() {
        assert_eq!(
            decide(Tier::Http, &Signal::Challenge),
            Next::Escalate(Tier::Tls)
        );
        assert_eq!(
            decide(Tier::Tls, &Signal::Challenge),
            Next::Escalate(Tier::Browser)
        );
    }

    #[test]
    fn the_top_rung_stops_escalating() {
        assert_eq!(decide(Tier::Browser, &Signal::Challenge), Next::Serve);
    }

    #[test]
    fn a_shell_escalates() {
        assert_eq!(
            decide(Tier::Http, &Signal::Shell),
            Next::Escalate(Tier::Tls)
        );
    }

    #[test]
    fn an_error_status_escalates_because_a_different_transport_may_differ() {
        assert_eq!(
            decide(Tier::Http, &Signal::ErrorStatus(403)),
            Next::Escalate(Tier::Tls)
        );
    }

    #[test]
    fn a_pdf_is_served_by_the_http_rung() {
        assert_eq!(decide(Tier::Http, &Signal::NotHtml), Next::Serve);
    }

    #[test]
    fn a_forced_render_starts_at_the_browser() {
        assert_eq!(starting_tier(true), Tier::Browser);
        assert_eq!(starting_tier(false), Tier::Http);
    }

    #[test]
    fn tier_names_match_the_wire_values() {
        // `fetch_method` is a closed set on the wire; these strings are it.
        assert_eq!(Tier::Http.name(), "http");
        assert_eq!(Tier::Tls.name(), "tls-impersonation");
        assert_eq!(Tier::Browser.name(), "browser");
    }
}
