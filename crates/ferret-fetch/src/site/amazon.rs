//! Amazon product pages: the listing's own record, and the robot check that is not one.
//!
//! A product page is a summary — title, byline, price, rating, review count, availability, the
//! bullet list — wrapped in recommendation carousels. The summary is what a reader asking "what is
//! this and what does it cost" wants, and it is what this extractor reads.
//!
//! # Hosts
//!
//! Amazon is one site per country: `amazon.com`, `amazon.co.uk`, `amazon.de`, … A suffix test on
//! `amazon.com` would miss every one of them, and a `contains("amazon")` test would match
//! `amazon.com.example.net`. The list below is the explicit set of storefront domains, matched
//! exactly (with an optional `www.`/`smile.` prefix), which is a list that is wrong only when Amazon
//! opens a new country.
//!
//! # The robot check
//!
//! A throttled request gets a 200 with "Enter the characters you see below" or "Sorry, we just need
//! to make sure you're not a robot". That page has no product record, and reading its prose as the
//! listing produces a summary of the check. The phrases produce [`Outcome::Blocked`], so the caller
//! learns the page was refused rather than that the product has no price.

use std::sync::OnceLock;

use serde_json::json;

use super::{Extractor, Outcome, SitePage, collapse, parse_int};

pub(crate) static AMAZON: Amazon = Amazon;

pub(crate) struct Amazon;

/// The storefront domains, without a prefix.
const STOREFRONTS: &[&str] = &[
    "amazon.com",
    "amazon.co.uk",
    "amazon.de",
    "amazon.fr",
    "amazon.it",
    "amazon.es",
    "amazon.ca",
    "amazon.com.au",
    "amazon.co.jp",
    "amazon.in",
    "amazon.cn",
    "amazon.com.br",
    "amazon.com.mx",
    "amazon.nl",
    "amazon.se",
    "amazon.pl",
    "amazon.sg",
    "amazon.ae",
    "amazon.sa",
    "amazon.eg",
    "amazon.com.tr",
];

/// Short-link hosts, which redirect to a storefront.
const SHORT_HOSTS: &[&str] = &["amzn.to", "a.co"];

/// Phrases on Amazon's robot-check page.
const BLOCK_PHRASES: &[&str] = &[
    "enter the characters you see below",
    "sorry, we just need to make sure you're not a robot",
    "to discuss automated access to amazon data",
];

const BLOCK_SCAN_BYTES: usize = 20_000;

struct Selectors {
    title: scraper::Selector,
    price: scraper::Selector,
    rating: scraper::Selector,
    reviews: scraper::Selector,
    bullets: scraper::Selector,
    byline: scraper::Selector,
    availability: scraper::Selector,
    captcha: scraper::Selector,
}

fn selectors() -> &'static Selectors {
    static SELECTORS: OnceLock<Selectors> = OnceLock::new();
    SELECTORS.get_or_init(|| Selectors {
        title: parse("#productTitle, #title"),
        price: parse("#corePriceDisplay_desktop_feature_div .a-price .a-offscreen, .a-price .a-offscreen, #priceblock_ourprice, #priceblock_dealprice, .a-price-whole"),
        rating: parse("[data-hook='rating-out-of-text'], #acrPopover, i.a-icon-star span.a-icon-alt"),
        reviews: parse("#acrCustomerReviewText, [data-hook='total-review-count']"),
        bullets: parse("#feature-bullets li, #featurebullets_feature_div li"),
        byline: parse("#bylineInfo, #brand"),
        availability: parse("#availability span, #availability"),
        captcha: parse("form[action*='validateCaptcha'], #captchacharacters"),
    })
}

fn parse(css: &str) -> scraper::Selector {
    scraper::Selector::parse(css).unwrap_or_else(|error| panic!("selector {css:?}: {error}"))
}

impl Extractor for Amazon {
    fn read(&self, html: &str, url: &url::Url) -> Outcome {
        if !is_amazon(url) {
            return Outcome::NoMatch;
        }
        if blocked(html)
            || scraper::Html::parse_document(html)
                .select(&selectors().captcha)
                .next()
                .is_some()
        {
            return Outcome::Blocked {
                extractor: "amazon",
                reason: "Amazon answered with a robot-check page instead of the listing",
            };
        }
        match read_product(html) {
            Some(page) => Outcome::Hit(page),
            None => Outcome::NoMatch,
        }
    }
}

fn is_amazon(url: &url::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    if SHORT_HOSTS.iter().any(|short| host == *short) {
        return true;
    }
    let bare = host
        .strip_prefix("www.")
        .or_else(|| host.strip_prefix("smile."))
        .unwrap_or(&host);
    STOREFRONTS.contains(&bare)
}

fn blocked(html: &str) -> bool {
    let head = &html[..html.len().min(BLOCK_SCAN_BYTES)];
    let lowered = head.to_ascii_lowercase();
    BLOCK_PHRASES.iter().any(|phrase| lowered.contains(phrase))
}

fn read_product(html: &str) -> Option<SitePage> {
    let document = scraper::Html::parse_document(html);
    let selectors = selectors();

    let title = document
        .select(&selectors.title)
        .next()
        .map(|element| collapse(&element.text().collect::<String>()))
        .filter(|title| !title.is_empty())?;

    let price = document
        .select(&selectors.price)
        .next()
        .map(|element| {
            element
                .value()
                .attr("title")
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| collapse(&element.text().collect::<String>()))
        })
        .filter(|price| !price.is_empty());

    let rating = document
        .select(&selectors.rating)
        .next()
        .map(|element| {
            element
                .value()
                .attr("title")
                .map(|title| title.trim().to_string())
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| collapse(&element.text().collect::<String>()))
        })
        .filter(|rating| !rating.is_empty());

    let review_count = document
        .select(&selectors.reviews)
        .next()
        .and_then(|element| parse_int(&collapse(&element.text().collect::<String>())));

    let byline = document
        .select(&selectors.byline)
        .next()
        .map(|element| collapse(&element.text().collect::<String>()))
        .filter(|byline| !byline.is_empty());

    let availability = document
        .select(&selectors.availability)
        .next()
        .map(|element| collapse(&element.text().collect::<String>()))
        .filter(|availability| !availability.is_empty());

    let mut bullets: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for bullet in document.select(&selectors.bullets) {
        let text = collapse(&bullet.text().collect::<String>());
        if !text.is_empty() && seen.insert(text.clone()) {
            bullets.push(text);
        }
    }

    // A page with a title and nothing else is a listing skeleton; the generic pass is more honest
    // about it than an empty record.
    if price.is_none() && bullets.is_empty() && rating.is_none() {
        return None;
    }

    let mut out = vec![format!("# {title}"), String::new()];
    let mut facts: Vec<String> = Vec::new();
    if let Some(byline) = byline.as_deref() {
        facts.push(format!("By: {byline}"));
    }
    if let Some(price) = price.as_deref() {
        facts.push(format!("Price: {price}"));
    }
    if let Some(rating) = rating.as_deref() {
        match review_count {
            Some(count) => facts.push(format!("Rating: {rating} ({count} reviews)")),
            None => facts.push(format!("Rating: {rating}")),
        }
    }
    if let Some(availability) = availability.as_deref() {
        facts.push(format!("Availability: {availability}"));
    }
    if !facts.is_empty() {
        out.push(facts.join(" | "));
        out.push(String::new());
    }
    if !bullets.is_empty() {
        out.push("## About this item".to_string());
        out.push(String::new());
        for bullet in &bullets {
            out.push(format!("- {bullet}"));
        }
    }

    let content_selector =
        "#feature-bullets, #featurebullets_feature_div, #productOverview_feature_div";
    let content_html = parser_html(&document, content_selector).unwrap_or_default();

    let record = json!({
        "kind": "product",
        "title": title,
        "byline": byline,
        "price": price,
        "rating": rating,
        "review_count": review_count,
        "availability": availability,
        "bullets": bullets,
    });

    Some(SitePage {
        extractor: "amazon",
        title,
        markdown: out.join("\n").trim().to_string(),
        content_html,
        record,
    })
}

fn parser_html(document: &scraper::Html, css: &str) -> Option<String> {
    let selector = scraper::Selector::parse(css).ok()?;
    document
        .select(&selector)
        .next()
        .map(|element| element.inner_html())
        .filter(|html| !html.trim().is_empty())
}
