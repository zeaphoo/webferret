//! Known consent and obstruction overlays.
//!
//! A clone captures the DOM after its JavaScript has run. A cookie banner that was visible at capture
//! time therefore becomes ordinary markup, and stripping scripts cannot undo it. This module names the
//! overlays worth removing and the CSS that hides anything a page re-creates while it is still live.
//!
//! The list is deliberately exact. Matching every `.modal`, `[role=dialog]` or class containing
//! "cookie" would delete search dialogs, navigation drawers, image lightboxes and even pages about
//! cookies. Unknown overlays can be handled with a site-specific rule rather than a broad guess.

/// Stable id for the style element both the render-time hider and the sanitizer use.
pub const STYLE_ID: &str = "ferret-overlays";

/// Element ids that belong to consent platforms or common obstruction banners.
pub const OVERLAY_IDS: &[&str] = &[
    "__consent",
    "onetrust-consent-sdk",
    "onetrust-banner-sdk",
    "onetrust-pc-dark-filter",
    "cybotcookiebotdialog",
    "cybotcookiebotdialogbodyunderlay",
    "usercentrics-root",
    "usercentrics-button",
    "didomi-host",
    "qc-cmp2-container",
    "truste-consent-track",
    "truste-consent-content",
    "cookie-notice",
    "cookie-law-info-bar",
    "cookie-law-info-again",
    "cookiebanner",
    "cookie-banner",
    "gdpr-banner",
    "gdpr-consent",
    "consent-banner",
    "consent-modal",
    "consent-popup",
    "cmp-banner",
    "cmp-container",
    "borlabs-cookie",
    "borlabs-cookie-box",
    "cmplz-cookiebanner-container",
    "moove_gdpr_cookie_info_bar",
    "hs-eu-cookie-confirmation",
    "age-gate",
    "newsletter-modal",
    "newsletter-popup",
    "intercom-container",
    "hubspot-messages-iframe-container",
    "crisp-chatbox",
    "tawkchat-container",
    "smartbanner",
];

/// Class names used by consent platforms and obstruction banners.
pub const OVERLAY_CLASSES: &[&str] = &[
    "md-consent",
    "md-consent__overlay",
    "cookieconsent",
    "cookie-consent",
    "cookie-banner",
    "cookie-notice",
    "cookie-popup",
    "cookie-modal",
    "consent-banner",
    "consent-modal",
    "consent-popup",
    "consent-overlay",
    "gdpr-banner",
    "gdpr-consent",
    "cmp-banner",
    "cmp-container",
    "cmplz-cookiebanner",
    "klaro",
    "borlabs-cookie",
    "didomi-popup",
    "osano-cm-window",
    "cc-window",
    "cc-banner",
    "age-gate",
    "newsletter-modal",
    "newsletter-popup",
    "smartbanner",
];

/// Data attributes that unambiguously mark a consent component.
pub const OVERLAY_ATTRIBUTES: &[(&str, &str)] = &[
    ("data-md-component", "consent"),
    ("data-cookie-consent", "true"),
    ("data-consent", "true"),
    ("data-consent-banner", "true"),
    ("data-consent-modal", "true"),
    ("data-cmp", "true"),
    ("data-testid", "cookie-policy-banner"),
];

/// Host fragments used by consent scripts that put their UI in an iframe.
pub const OVERLAY_HOSTS: &[&str] = &[
    "onetrust.com",
    "cookiebot.com",
    "usercentrics.eu",
    "didomi.io",
    "quantcast.com",
    "trustarc.com",
    "osano.com",
    "sourcepoint.com",
    "cookielaw.org",
];

/// Classes that a modal library puts on `<body>`/`<html>` while it locks scrolling. They must be
/// removed together with the overlay or the page still cannot scroll.
pub const LOCK_CLASSES: &[&str] = &[
    "modal-open",
    "no-scroll",
    "overflow-hidden",
    "consent-open",
    "md-consent-open",
];

/// The CSS installed before the snapshot and again in the saved page. Any rule that survives in a
/// shadow root or is re-created by a page is hidden by the browser, not by the sanitizer alone.
pub const HIDE_CSS: &str = r#"
#__consent,
#onetrust-consent-sdk,
#onetrust-banner-sdk,
#onetrust-pc-dark-filter,
#CybotCookiebotDialog,
#CybotCookiebotDialogBodyUnderlay,
#usercentrics-root,
#usercentrics-button,
#didomi-host,
#qc-cmp2-container,
#truste-consent-track,
#truste-consent-content,
#cookie-notice,
#cookie-law-info-bar,
#cookie-law-info-again,
#cookiebanner,
#cookie-banner,
#gdpr-banner,
#gdpr-consent,
#consent-banner,
#consent-modal,
#consent-popup,
#cmp-banner,
#cmp-container,
#borlabs-cookie,
#borlabs-cookie-box,
#cmplz-cookiebanner-container,
#moove_gdpr_cookie_info_bar,
#hs-eu-cookie-confirmation,
#age-gate,
#newsletter-modal,
#newsletter-popup,
#intercom-container,
#hubspot-messages-iframe-container,
#crisp-chatbox,
#tawkchat-container,
#smartbanner,
.md-consent,
.md-consent__overlay,
.cookieconsent,
.cookie-consent,
.cookie-banner,
.cookie-notice,
.cookie-popup,
.cookie-modal,
.consent-banner,
.consent-modal,
.consent-popup,
.consent-overlay,
.gdpr-banner,
.gdpr-consent,
.cmp-banner,
.cmp-container,
.cmplz-cookiebanner,
.klaro,
.borlabs-cookie,
.didomi-popup,
.osano-cm-window,
.cc-window,
.cc-banner,
.age-gate,
.newsletter-modal,
.newsletter-popup,
.smartbanner,
[data-md-component="consent"],
[data-cookie-consent="true"],
[data-consent="true"],
[data-consent-banner="true"],
[data-consent-modal="true"],
[data-cmp="true"] {
  display: none !important;
  visibility: hidden !important;
  pointer-events: none !important;
}
html,
body {
  overflow: auto !important;
  position: static !important;
}
"#;

/// The built-in CSS plus caller-supplied selectors (for a site-specific overlay this build does not
/// know). Selectors are inserted verbatim; an invalid selector is ignored by the browser rather than
/// breaking the page.
#[must_use]
pub fn css(extra_selectors: &[String]) -> String {
    let mut css = HIDE_CSS.to_string();
    if extra_selectors.is_empty() {
        return css;
    }
    css.push('\n');
    css.push_str(&extra_selectors.join(",\n"));
    css.push_str(" { display: none !important; visibility: hidden !important; pointer-events: none !important; }\n");
    css
}

/// Whether an element id names a known overlay.
#[must_use]
pub fn is_overlay_id(id: &str) -> bool {
    OVERLAY_IDS
        .iter()
        .any(|known| id.eq_ignore_ascii_case(known))
}

/// Whether any class token names a known overlay.
#[must_use]
pub fn is_overlay_class(classes: &str) -> bool {
    classes.split_whitespace().any(|class| {
        OVERLAY_CLASSES
            .iter()
            .any(|known| class.eq_ignore_ascii_case(known))
    })
}

/// Whether a data attribute/value pair marks a consent component.
#[must_use]
pub fn is_overlay_attribute(name: &str, value: &str) -> bool {
    OVERLAY_ATTRIBUTES.iter().any(|(known_name, known_value)| {
        name.eq_ignore_ascii_case(known_name) && value.eq_ignore_ascii_case(known_value)
    })
}

/// Whether a URL points at a known consent-hosted iframe.
#[must_use]
pub fn is_overlay_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    OVERLAY_HOSTS.iter().any(|host| lower.contains(host))
}

/// Whether this element should be removed as an obstruction overlay.
#[must_use]
pub fn is_overlay_element(
    tag: &str,
    id: Option<&str>,
    classes: Option<&str>,
    attrs: &[(&str, &str)],
) -> bool {
    if id.is_some_and(is_overlay_id) || classes.is_some_and(is_overlay_class) {
        return true;
    }
    if attrs
        .iter()
        .any(|(name, value)| is_overlay_attribute(name, value))
    {
        return true;
    }
    // A consent-hosted iframe is an overlay by provenance even when its wrapper has a generic name.
    (tag.eq_ignore_ascii_case("iframe") || tag.eq_ignore_ascii_case("frame"))
        && attrs
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("src") && is_overlay_url(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mkdocs_consent_banner_is_named() {
        assert!(is_overlay_id("__consent"));
        assert!(is_overlay_class("md-consent md-consent__overlay"));
        assert!(is_overlay_attribute("data-md-component", "consent"));
    }

    #[test]
    fn a_generic_dialog_is_not_a_consent_overlay() {
        assert!(!is_overlay_element(
            "dialog",
            Some("search"),
            Some("md-search__dialog"),
            &[("open", "")]
        ));
    }

    #[test]
    fn a_known_consent_iframe_is_recognised() {
        assert!(is_overlay_element(
            "iframe",
            None,
            None,
            &[("src", "https://cdn.cookiebot.com/uc.js")]
        ));
    }

    #[test]
    fn an_unknown_overlay_is_left_alone() {
        assert!(!is_overlay_id("my-dialog"));
        assert!(!is_overlay_class("cookie-recipe"));
    }

    #[test]
    fn caller_selectors_are_appended_to_the_hide_css() {
        let css = css(&[".my-overlay".to_string(), "#site-popup".to_string()]);
        assert!(css.contains("\n.my-overlay,\n#site-popup"));
        assert!(css.contains("display: none !important"));
    }
}
