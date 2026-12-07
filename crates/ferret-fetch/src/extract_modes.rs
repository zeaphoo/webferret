//! `extract`'s composing modes: `structured` and `brand`.
//!
//! Both are strictly heuristic — no JSON Schema, no model, no network. `brand` deliberately does
//! not fetch a logo to sample its palette: that is a second request and a quantiser, and a brand
//! answer that silently costs two network round-trips is the kind of thing a caller cannot budget.
//! The honesty rules are the reference's:
//!
//! * `name` comes from an explicit source (JSON-LD, `og:site_name`, a logo's `alt`), never from the
//!   `<title>` tail;
//! * a favicon never becomes `logo_url`;
//! * every colour and font carries where it came from in `provenance`.
//!
//! `docs/spec/extract-modes.md` is the written form.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use scraper::{ElementRef, Html, Selector};
use serde_json::{Map, Value, json};

const MAX_ITEMS: usize = 200;
const MAX_VALUE_CHARS: usize = 400;
const MAX_COLORS: usize = 8;
const MAX_FONTS: usize = 5;

// ---------------------------------------------------------------- structured

/// Everything schema-free the page offers at once.
pub fn structured(html: &str) -> Value {
    let doc = Html::parse_document(html);
    json!({
        "tables": crate::extract_tool::table_list(html),
        "definitions": definitions(&doc),
        "jsonld": crate::extract_tool::jsonld_blocks(&doc),
        "chart_hints": chart_hints(&doc),
        "key_value_pairs": key_value_pairs(&doc),
    })
}

pub(crate) fn sel(css: &str) -> Option<Selector> {
    Selector::parse(css).ok()
}

fn element_text(element: &ElementRef<'_>) -> String {
    collapse(&element.text().collect::<Vec<_>>().join(" "))
}

pub(crate) fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn truncate(text: &str, max: usize) -> String {
    let collapsed = collapse(text);
    if collapsed.chars().count() <= max {
        return collapsed;
    }
    let mut out: String = collapsed.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn definitions(doc: &Html) -> Vec<Value> {
    let Some(dl) = sel("dl") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for list in doc.select(&dl) {
        let mut pending: Option<String> = None;
        let mut buffer: Vec<String> = Vec::new();
        for child in list.children().filter_map(ElementRef::wrap) {
            match child.value().name() {
                "dt" => {
                    flush_definition(&mut out, &mut pending, &mut buffer);
                    pending = Some(truncate(&element_text(&child), MAX_VALUE_CHARS));
                }
                "dd" if pending.is_some() => {
                    let text = element_text(&child);
                    if !text.is_empty() {
                        buffer.push(text);
                    }
                }
                _ => {}
            }
            if out.len() >= MAX_ITEMS {
                break;
            }
        }
        flush_definition(&mut out, &mut pending, &mut buffer);
        if out.len() >= MAX_ITEMS {
            break;
        }
    }
    out
}

fn flush_definition(out: &mut Vec<Value>, pending: &mut Option<String>, buffer: &mut Vec<String>) {
    if let Some(term) = pending.take()
        && !buffer.is_empty()
        && out.len() < MAX_ITEMS
    {
        out.push(json!({
            "term": term,
            "description": truncate(&buffer.join(" "), MAX_VALUE_CHARS),
        }));
    }
    buffer.clear();
}

fn chart_hints(doc: &Html) -> Vec<Value> {
    let (Some(figures), Some(svgs), Some(captions), Some(titles)) =
        (sel("figure"), sel("svg"), sel("figcaption"), sel("title"))
    else {
        return Vec::new();
    };
    let mut out: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // One hint per SVG, with the caption of the figure that encloses it.
    for svg in doc.select(&svgs) {
        let title = svg
            .select(&titles)
            .next()
            .map(|t| element_text(&t))
            .filter(|t| !t.is_empty());
        let aria = svg
            .value()
            .attr("aria-label")
            .map(collapse)
            .filter(|a| !a.is_empty());
        let caption = enclosing_caption(doc, &svg, &figures, &captions);
        if title.is_none() && aria.is_none() && caption.is_none() {
            continue;
        }
        let key = format!(
            "{}|{}|{}",
            title.as_deref().unwrap_or(""),
            aria.as_deref().unwrap_or(""),
            caption.as_deref().unwrap_or("")
        );
        if !seen.insert(key) {
            continue;
        }
        out.push(hint_value(
            title.as_deref(),
            aria.as_deref(),
            caption.as_deref(),
            infer_chart_type(
                &format!(
                    "{} {} {}",
                    title.as_deref().unwrap_or(""),
                    aria.as_deref().unwrap_or(""),
                    caption.as_deref().unwrap_or("")
                ),
                svg.value().attr("role").unwrap_or(""),
            ),
        ));
        if out.len() >= MAX_ITEMS {
            return out;
        }
    }

    // A figure whose chart is an image or a canvas still carries prose context.
    for figure in doc.select(&figures) {
        if figure.select(&svgs).next().is_some() {
            continue;
        }
        let Some(caption) = figure
            .select(&captions)
            .next()
            .map(|c| element_text(&c))
            .filter(|c| !c.is_empty())
        else {
            continue;
        };
        if !seen.insert(format!("||{caption}")) {
            continue;
        }
        out.push(hint_value(
            None,
            None,
            Some(&caption),
            infer_chart_type(&caption, ""),
        ));
        if out.len() >= MAX_ITEMS {
            break;
        }
    }
    out
}

/// The caption of the figure that encloses `element`, when there is one.
fn enclosing_caption(
    doc: &Html,
    element: &ElementRef<'_>,
    figures: &Selector,
    captions: &Selector,
) -> Option<String> {
    let needle = element.html();
    for figure in doc.select(figures) {
        if !figure.html().contains(&needle) {
            continue;
        }
        let caption = figure.select(captions).next().map(|c| element_text(&c));
        if caption.as_deref().is_some_and(|c| !c.is_empty()) {
            return caption;
        }
    }
    None
}

fn hint_value(title: Option<&str>, aria: Option<&str>, caption: Option<&str>, kind: &str) -> Value {
    let mut map = Map::new();
    if let Some(title) = title {
        map.insert(
            "title".into(),
            Value::String(truncate(title, MAX_VALUE_CHARS)),
        );
    }
    if let Some(aria) = aria {
        map.insert(
            "aria_label".into(),
            Value::String(truncate(aria, MAX_VALUE_CHARS)),
        );
    }
    if let Some(caption) = caption {
        map.insert(
            "figcaption".into(),
            Value::String(truncate(caption, MAX_VALUE_CHARS)),
        );
    }
    map.insert("type_hint".into(), Value::String(kind.to_string()));
    Value::Object(map)
}

fn infer_chart_type(text: &str, role: &str) -> &'static str {
    let lower = format!("{text} {role}").to_ascii_lowercase();
    if lower.contains("diagram") || lower.contains("flow") {
        "diagram"
    } else if lower.contains("chart") || lower.contains("graph") || lower.contains("plot") {
        "chart"
    } else {
        "graph"
    }
}

fn key_value_pairs(doc: &Html) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push = |key: &str, value: &str, source: &str| {
        let key = truncate(key, MAX_VALUE_CHARS);
        let value = truncate(value, MAX_VALUE_CHARS);
        if key.is_empty() || value.is_empty() || key == value {
            return;
        }
        if !seen.insert(format!("{}|{}", key.to_lowercase(), value.to_lowercase())) {
            return;
        }
        if out.len() >= MAX_ITEMS {
            return;
        }
        out.push(json!({ "key": key, "value": value, "source": source }));
    };

    if let Some(itemprop) = sel("[itemprop]") {
        for element in doc.select(&itemprop).take(MAX_ITEMS) {
            let key = element.value().attr("itemprop").unwrap_or("").trim();
            let value = element
                .value()
                .attr("content")
                .map(collapse)
                .unwrap_or_else(|| element_text(&element));
            push(key, &value, "microdata");
        }
    }

    if let Some(pairs) = sel("[data-label][data-value], [data-key][data-value]") {
        for element in doc.select(&pairs).take(MAX_ITEMS) {
            let key = element
                .value()
                .attr("data-label")
                .or_else(|| element.value().attr("data-key"))
                .unwrap_or("")
                .trim();
            let value = element.value().attr("data-value").unwrap_or("").trim();
            push(key, value, "data-attr");
        }
    }

    if let (Some(rows), Some(label), Some(value)) = (
        sel("[class*=\"row\"], [class*=\"spec\"], [class*=\"field\"]"),
        sel("[class*=\"label\"], [class*=\"name\"], [class*=\"key\"], dt, th"),
        sel("[class*=\"value\"], [class*=\"data\"], dd, td"),
    ) {
        for row in doc.select(&rows).take(5 * MAX_ITEMS) {
            let (Some(label), Some(value)) = (row.select(&label).next(), row.select(&value).next())
            else {
                continue;
            };
            let key = element_text(&label);
            if key.chars().count() > 100 {
                continue;
            }
            push(&key, &element_text(&value), "comparison-grid");
        }
    }

    if let Some(lines) = sel("li, p") {
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^([A-Z][A-Za-z0-9 _-]{1,40}):\s+(.+)$").expect("a literal pattern")
        });
        for element in doc.select(&lines).take(10 * MAX_ITEMS) {
            let text = element_text(&element);
            if text.is_empty() || text.chars().count() > 300 {
                continue;
            }
            if let Some(captures) = PATTERN.captures(&text) {
                push(&captures[1], &captures[2], "text-pattern");
            }
        }
    }
    out
}

// ---------------------------------------------------------------- brand

/// The brand surface of a page: names, marks, colours, fonts and social identities.
pub fn brand(html: &str, base_url: &str) -> Value {
    let doc = Html::parse_document(html);
    let base = (!base_url.trim().is_empty()).then_some(base_url);
    let jsonld = crate::extract_tool::jsonld_blocks(&doc);
    let org = find_node(
        &jsonld,
        &[
            "organization",
            "corporation",
            "localbusiness",
            "brand",
            "website",
        ],
    );

    let og_name = meta(&doc, "og:site_name");
    let mut name = org
        .and_then(|node| string_field(node, &["name"]))
        .or_else(|| og_name.clone());

    let description = org
        .and_then(|node| string_field(node, &["description", "slogan"]))
        .or_else(|| {
            meta_any(
                &doc,
                &["og:description", "twitter:description", "description"],
            )
        });
    let tagline = meta(&doc, "og:title").filter(|title| Some(title) != name.as_ref());

    let mut logo_source = "unknown";
    let jsonld_logo = org
        .and_then(|node| image_field(node, &["logo", "image"]))
        .and_then(|raw| resolve(base, &raw));
    let og_logo = meta_any(&doc, &["og:logo", "twitter:logo"]).and_then(|raw| resolve(base, &raw));
    let mut logo_url = None;
    for (candidate, source) in [(jsonld_logo, "json-ld"), (og_logo, "og:logo")] {
        if let Some(url) = candidate {
            logo_url = Some(url);
            logo_source = source;
            break;
        }
    }
    if logo_url.is_none()
        && let Some(heuristic) = heuristic_logo(&doc, base)
    {
        logo_url = Some(heuristic.0);
        logo_source = "heuristic";
        if name.is_none() {
            name = heuristic.1;
        }
    }
    let favicon_url = best_icon(&doc, base);
    let og_image_url = meta_any(
        &doc,
        &[
            "og:image",
            "og:image:secure_url",
            "twitter:image",
            "twitter:image:src",
        ],
    )
    .and_then(|raw| resolve(base, &raw));

    let (colors, colors_source) = brand_colors(&doc);
    let (fonts, fonts_source) = brand_fonts(&doc);
    let social_links = social_links(&doc, org, base);

    let mut out = Map::new();
    if let Some(name) = name {
        out.insert(
            "name".into(),
            Value::String(truncate(&name, MAX_VALUE_CHARS)),
        );
    }
    if let Some(tagline) = tagline {
        out.insert(
            "tagline".into(),
            Value::String(truncate(&tagline, MAX_VALUE_CHARS)),
        );
    }
    if let Some(description) = description {
        out.insert(
            "description".into(),
            Value::String(truncate(&description, MAX_VALUE_CHARS)),
        );
    }
    if let Some(logo) = logo_url {
        out.insert("logo_url".into(), Value::String(logo));
    }
    if let Some(favicon) = favicon_url {
        out.insert("favicon_url".into(), Value::String(favicon));
    }
    if let Some(image) = og_image_url {
        out.insert("og_image_url".into(), Value::String(image));
    }
    if !colors.is_empty() {
        out.insert("primary_colors".into(), json!(colors));
    }
    if !fonts.headings.is_empty() || !fonts.body.is_empty() {
        out.insert(
            "fonts".into(),
            json!({ "headings": fonts.headings, "body": fonts.body }),
        );
    }
    if !social_links.is_empty() {
        out.insert("social_links".into(), Value::Object(social_links));
    }
    let mut provenance = Map::new();
    if out.contains_key("logo_url") {
        provenance.insert("logo".into(), Value::String(logo_source.into()));
    }
    if out.contains_key("primary_colors") {
        provenance.insert("colors".into(), Value::String(colors_source.into()));
    }
    if out.contains_key("fonts") {
        provenance.insert("fonts".into(), Value::String(fonts_source.into()));
    }
    if !provenance.is_empty() {
        out.insert("provenance".into(), Value::Object(provenance));
    }
    Value::Object(out)
}

pub(crate) fn meta(doc: &Html, name: &str) -> Option<String> {
    let selector = sel(&format!("meta[name=\"{name}\"], meta[property=\"{name}\"]"))?;
    doc.select(&selector)
        .next()
        .and_then(|element| element.value().attr("content"))
        .map(collapse)
        .filter(|content| !content.is_empty())
}

pub(crate) fn meta_any(doc: &Html, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| meta(doc, name))
}

pub(crate) fn resolve(base: Option<&str>, raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.to_ascii_lowercase().starts_with("javascript:")
        || raw.to_ascii_lowercase().starts_with("data:")
        || raw.to_ascii_lowercase().starts_with("file:")
    {
        return None;
    }
    match base.and_then(|base| url::Url::parse(base).ok()) {
        Some(base) => base.join(raw).ok().map(|url| url.to_string()),
        None => url::Url::parse(raw).ok().map(|url| url.to_string()),
    }
}

/// Find the first JSON-LD node whose `@type` matches one of `types`, depth-first.
pub(crate) fn find_node<'a>(blocks: &'a [Value], types: &[&str]) -> Option<&'a Value> {
    fn visit<'a>(node: &'a Value, types: &[&str]) -> Option<&'a Value> {
        match node {
            Value::Array(items) => items.iter().find_map(|item| visit(item, types)),
            Value::Object(map) => {
                let matched = match map.get("@type") {
                    Some(Value::String(kind)) => types.iter().any(|t| t.eq_ignore_ascii_case(kind)),
                    Some(Value::Array(kinds)) => kinds.iter().any(|kind| {
                        kind.as_str()
                            .is_some_and(|kind| types.iter().any(|t| t.eq_ignore_ascii_case(kind)))
                    }),
                    _ => false,
                };
                if matched {
                    return Some(node);
                }
                map.values().find_map(|value| visit(value, types))
            }
            _ => None,
        }
    }
    blocks.iter().find_map(|block| visit(block, types))
}

pub(crate) fn string_field(node: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        node.get(*key)
            .and_then(Value::as_str)
            .map(collapse)
            .filter(|value| !value.is_empty())
    })
}

pub(crate) fn image_field(node: &Value, keys: &[&str]) -> Option<String> {
    fn image_url(value: &Value) -> Option<String> {
        match value {
            Value::String(url) => Some(url.clone()),
            Value::Array(items) => items.iter().find_map(image_url),
            Value::Object(map) => ["url", "@id", "contentUrl"]
                .iter()
                .find_map(|key| map.get(*key).and_then(Value::as_str).map(str::to_string)),
            _ => None,
        }
    }
    keys.iter()
        .find_map(|key| node.get(*key).and_then(image_url))
        .filter(|url| !url.trim().is_empty())
}

fn heuristic_logo(doc: &Html, base: Option<&str>) -> Option<(String, Option<String>)> {
    let selector = sel(
        "header img, nav img, [class*=\"logo\"] img, img[class*=\"logo\"], \
         img[alt*=\"logo\"], img[alt*=\"Logo\"]",
    )?;
    for image in doc.select(&selector) {
        let src = ["src", "data-src", "data-lazy-src"]
            .iter()
            .find_map(|attr| image.value().attr(attr))
            .or_else(|| {
                image
                    .value()
                    .attr("srcset")
                    .and_then(|srcset| srcset.split(',').next())
                    .map(|candidate| candidate.split_whitespace().next().unwrap_or(""))
            });
        if let Some(url) = src.and_then(|src| resolve(base, src)) {
            let alt = image
                .value()
                .attr("alt")
                .map(collapse)
                .filter(|alt| !alt.is_empty() && !alt.eq_ignore_ascii_case("logo"));
            return Some((url, alt));
        }
    }
    None
}

fn best_icon(doc: &Html, base: Option<&str>) -> Option<String> {
    let selector = sel(
        "link[rel~=\"icon\"], link[rel=\"shortcut icon\"], link[rel=\"apple-touch-icon\"], \
         link[rel=\"apple-touch-icon-precomposed\"], link[rel=\"mask-icon\"]",
    )?;
    let mut best: Option<(String, usize)> = None;
    for link in doc.select(&selector) {
        let Some(url) = link
            .value()
            .attr("href")
            .and_then(|href| resolve(base, href))
        else {
            continue;
        };
        let rel = link.value().attr("rel").unwrap_or("").to_ascii_lowercase();
        let kind = link.value().attr("type").unwrap_or("").to_ascii_lowercase();
        let sizes = link
            .value()
            .attr("sizes")
            .unwrap_or("")
            .to_ascii_lowercase();
        let weight = if kind.contains("svg") || url.to_ascii_lowercase().contains(".svg") {
            1000
        } else if rel.contains("apple-touch-icon") {
            180
        } else if sizes == "any" {
            256
        } else {
            sizes
                .split('x')
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(1)
        };
        if best.as_ref().is_none_or(|(_, current)| weight > *current) {
            best = Some((url, weight));
        }
    }
    if let Some((url, _)) = best {
        return Some(url);
    }
    // Many sites still serve /favicon.ico without declaring it.
    resolve(base, "/favicon.ico")
}

fn brand_colors(doc: &Html) -> (Vec<String>, &'static str) {
    static VAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)--(?:brand-primary|color-primary|primary|brand|accent|color-accent|theme-primary)(?:-\d+)?\s*:\s*([^;{}]+)",
        )
        .expect("a literal pattern")
    });
    static HEX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)#(?:[0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})\b").expect("a literal")
    });
    static RGB: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)rgba?\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})").expect("a literal")
    });

    let css = css_text(doc);
    let mut colors: Vec<String> = Vec::new();
    for capture in VAR.captures_iter(&css) {
        let value = &capture[1];
        for hex in HEX.find_iter(value) {
            push_unique(&mut colors, hex.as_str().to_ascii_lowercase());
        }
        for rgb in RGB.captures_iter(value) {
            let (r, g, b) = (
                rgb[1].parse::<u8>().unwrap_or(0),
                rgb[2].parse::<u8>().unwrap_or(0),
                rgb[3].parse::<u8>().unwrap_or(0),
            );
            push_unique(&mut colors, format!("#{r:02x}{g:02x}{b:02x}"));
        }
        if colors.len() >= MAX_COLORS {
            break;
        }
    }
    colors.truncate(MAX_COLORS);
    if colors.is_empty() {
        (colors, "unknown")
    } else {
        (colors, "css-vars")
    }
}

fn push_unique(items: &mut Vec<String>, value: String) {
    if !value.is_empty() && !items.contains(&value) && items.len() < MAX_COLORS {
        items.push(value);
    }
}

#[derive(Default)]
struct Fonts {
    headings: Vec<String>,
    body: Vec<String>,
}

fn brand_fonts(doc: &Html) -> (Fonts, &'static str) {
    static HEADING_VAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)--font-(?:heading|headings|display|brand|title|serif)\s*:\s*([^;{}]+)")
            .expect("a literal")
    });
    static BODY_VAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)--font-(?:body|sans|base|primary|text)\s*:\s*([^;{}]+)")
            .expect("a literal")
    });

    let mut fonts = Fonts::default();
    let css = css_text(doc);
    for capture in HEADING_VAR.captures_iter(&css) {
        push_fonts(&mut fonts.headings, &capture[1]);
    }
    for capture in BODY_VAR.captures_iter(&css) {
        push_fonts(&mut fonts.body, &capture[1]);
    }
    if !fonts.headings.is_empty() || !fonts.body.is_empty() {
        return (fonts, "css-vars");
    }

    // Inline `style="font-family: …"` on a heading is a deliberate choice; on body text it is not
    // necessarily, so only headings are read here.
    if let Some(headings) = sel("h1[style], h2[style], h3[style], h4[style], h5[style], h6[style]")
    {
        static FAMILY: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)font-family\s*:\s*([^;]+)").expect("a literal"));
        for element in doc.select(&headings) {
            if let Some(style) = element.value().attr("style")
                && let Some(capture) = FAMILY.captures(style)
            {
                push_fonts(&mut fonts.headings, &capture[1]);
            }
        }
    }
    if !fonts.headings.is_empty() {
        return (fonts, "inline-style");
    }

    // Google Fonts links: family=First:wght@400;700|Second.
    if let Some(links) = sel("link[href*=\"fonts.googleapis.com\"]")
        && let Some(link) = doc.select(&links).next()
        && let Some(href) = link.value().attr("href")
    {
        let families = google_families(href);
        if let Some(first) = families.first() {
            push_unique_font(&mut fonts.headings, first.clone());
        }
        if let Some(second) = families.get(1) {
            push_unique_font(&mut fonts.body, second.clone());
        }
        for extra in families.iter().skip(2) {
            push_unique_font(&mut fonts.headings, extra.clone());
        }
        if !fonts.headings.is_empty() || !fonts.body.is_empty() {
            return (fonts, "google-fonts-link");
        }
    }
    (fonts, "unknown")
}

fn google_families(href: &str) -> Vec<String> {
    let Some(query) = href.split_once('?').map(|(_, query)| query) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for pair in query.split('&') {
        let Some(value) = pair
            .strip_prefix("family=")
            .or_else(|| pair.strip_prefix("family="))
        else {
            continue;
        };
        let decoded = value.replace('+', " ");
        for family in decoded.split('|') {
            let family = family.split(':').next().unwrap_or(family).trim();
            if !family.is_empty() {
                out.push(family.to_string());
            }
        }
    }
    out
}

fn push_fonts(target: &mut Vec<String>, value: &str) {
    for family in value.split(',') {
        let family = family.trim().trim_matches(|c| c == '"' || c == '\'');
        if family.is_empty() {
            continue;
        }
        push_unique_font(target, family.to_string());
    }
}

fn push_unique_font(target: &mut Vec<String>, family: String) {
    const GENERIC: &[&str] = &[
        "serif",
        "sans-serif",
        "monospace",
        "cursive",
        "fantasy",
        "system-ui",
        "ui-sans-serif",
        "ui-serif",
        "ui-monospace",
        "ui-rounded",
        "inherit",
        "initial",
        "unset",
        "revert",
        "revert-layer",
        "apple-system",
        "-apple-system",
        "blinkmacsystemfont",
        "segoe ui",
        "roboto",
        "helvetica neue",
        "helvetica",
        "arial",
        "sans",
        "sans serif",
    ];
    let lower = family.to_ascii_lowercase();
    if !GENERIC.contains(&lower.as_str())
        && !target
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&family))
        && target.len() < MAX_FONTS
    {
        target.push(family);
    }
}

fn css_text(doc: &Html) -> String {
    let mut css = String::new();
    if let Some(styles) = sel("style") {
        for style in doc.select(&styles) {
            css.push_str(&style.text().collect::<Vec<_>>().join(" "));
            css.push('\n');
        }
    }
    // A palette is often declared on <body style> rather than in a stylesheet.
    for element in doc.select(&sel("body, :root, html").unwrap_or_else(|| unreachable!())) {
        if let Some(style) = element.value().attr("style") {
            css.push_str(style);
            css.push('\n');
        }
    }
    css
}

/// Social identities, from anchors and JSON-LD `sameAs`.
fn social_links(doc: &Html, org: Option<&Value>, base: Option<&str>) -> Map<String, Value> {
    let mut out = Map::new();
    let mut candidates: Vec<String> = Vec::new();
    if let Some(anchors) = sel("a[href]") {
        for anchor in doc.select(&anchors) {
            if let Some(href) = anchor.value().attr("href")
                && let Some(absolute) = resolve(base, href)
            {
                candidates.push(absolute);
            }
        }
    }
    if let Some(node) = org
        && let Some(same_as) = node.get("sameAs")
    {
        match same_as {
            Value::String(url) => candidates.push(url.clone()),
            Value::Array(items) => {
                candidates.extend(items.iter().filter_map(Value::as_str).map(str::to_string))
            }
            _ => {}
        }
    }
    for url in candidates {
        if let Some((platform, canonical)) = categorize_social(&url)
            && !out.contains_key(platform)
        {
            out.insert(platform.to_string(), Value::String(canonical));
        }
    }
    out
}

fn categorize_social(url: &str) -> Option<(&'static str, String)> {
    let patterns: &[(&str, &str)] = &[
        (
            r"(?i)^https?://(?:www\.)?(?:twitter\.com|x\.com)/([^/?#]+)",
            "twitter",
        ),
        (r"(?i)^https?://(?:www\.)?github\.com/([^/?#]+)", "github"),
        (
            r"(?i)^https?://(?:www\.)?linkedin\.com/(?:company|in|school)/([^/?#]+)",
            "linkedin",
        ),
        (
            r"(?i)^https?://(?:www\.)?youtube\.com/(?:c/|channel/|@)?([^/?#]+)",
            "youtube",
        ),
        (
            r"(?i)^https?://(?:www\.)?discord\.(?:com|gg)/(?:invite/)?([^/?#]+)",
            "discord",
        ),
        (
            r"(?i)^https?://(?:www\.)?facebook\.com/([^/?#]+)",
            "facebook",
        ),
        (
            r"(?i)^https?://(?:www\.)?instagram\.com/([^/?#]+)",
            "instagram",
        ),
        (
            r"(?i)^https?://(?:[^./]+\.)*(?:mastodon|hachyderm|infosec|fosstodon)\.[^/]+/@([^/?#]+)",
            "mastodon",
        ),
        (r"(?i)^https?://(?:www\.)?tiktok\.com/@([^/?#]+)", "tiktok"),
    ];
    for (pattern, platform) in patterns {
        let re = Regex::new(pattern).ok()?;
        let Some(captures) = re.captures(url) else {
            continue;
        };
        let handle = captures.get(1).map(|m| m.as_str().trim_end_matches('/'));
        let canonical = match (*platform, handle) {
            ("twitter", Some(handle)) => format!("https://twitter.com/{handle}"),
            ("github", Some(handle)) => format!("https://github.com/{handle}"),
            (_, _) => url
                .split('?')
                .next()
                .unwrap_or(url)
                .trim_end_matches('/')
                .to_string(),
        };
        return Some((platform, canonical));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"
    <html lang="en"><head>
      <title>A page</title>
      <meta property="og:site_name" content="Example Inc">
      <meta property="og:title" content="Build better things">
      <meta property="og:description" content="We build things.">
      <meta property="og:image" content="/hero.png">
      <meta property="og:logo" content="https://cdn.example/logo.png">
      <link rel="icon" href="/favicon.svg" type="image/svg+xml">
      <link rel="apple-touch-icon" sizes="180x180" href="/apple.png">
      <link href="https://fonts.googleapis.com/css2?family=Inter:wght@400;700&family=Source+Serif+4&display=swap" rel="stylesheet">
      <style>
        :root { --brand-primary: #1a2b3c; --color-accent: rgb(255, 0, 0); --font-heading: "Inter", sans-serif; --font-body: Georgia, serif; }
      </style>
      <script type="application/ld+json">{"@type":"Organization","name":"Example Inc","sameAs":["https://github.com/example"]}</script>
    </head><body>
      <header><a href="/"><img src="/logo.png" alt="Example Inc"></a></header>
      <dl><dt>Term</dt><dd>Definition one</dd><dd>Definition two</dd></dl>
      <figure><figcaption>Revenue by quarter</figcaption><svg role="img"><title>Revenue chart</title></svg></figure>
      <div itemprop="price" content="19.99">19.99</div>
      <div class="row"><span class="label">Weight</span><span class="value">1.2 kg</span></div>
      <p>Material: aluminium alloy</p>
      <a href="https://twitter.com/example">X</a>
      <a href="https://github.com/example">GitHub</a>
      <table><tr><th>k</th><th>v</th></tr><tr><td>a</td><td>b</td></tr></table>
    </body></html>
    "#;

    #[test]
    fn structured_composes_tables_definitions_jsonld_charts_and_pairs() {
        let data = structured(PAGE);
        assert!(data["tables"].as_array().is_some_and(|t| !t.is_empty()));
        assert_eq!(data["definitions"][0]["term"], "Term");
        assert_eq!(
            data["definitions"][0]["description"],
            "Definition one Definition two"
        );
        assert_eq!(data["jsonld"][0]["name"], "Example Inc");
        let hints = data["chart_hints"].as_array().unwrap();
        assert!(
            hints
                .iter()
                .any(|h| h["figcaption"] == "Revenue by quarter")
        );
        let pairs = data["key_value_pairs"].as_array().unwrap();
        assert!(
            pairs
                .iter()
                .any(|p| p["source"] == "microdata" && p["key"] == "price")
        );
        assert!(pairs.iter().any(|p| p["source"] == "comparison-grid"));
        assert!(pairs.iter().any(|p| p["source"] == "text-pattern"));
    }

    #[test]
    fn brand_reports_sources_and_never_promotes_a_favicon_to_a_logo() {
        let data = brand(PAGE, "https://example.com/pricing");
        assert_eq!(data["name"], "Example Inc");
        assert_eq!(data["tagline"], "Build better things");
        assert_eq!(data["logo_url"], "https://cdn.example/logo.png");
        assert_eq!(data["favicon_url"], "https://example.com/favicon.svg");
        assert_eq!(data["og_image_url"], "https://example.com/hero.png");
        assert_eq!(data["provenance"]["logo"], "og:logo");
        assert_eq!(data["provenance"]["colors"], "css-vars");
        assert_eq!(data["provenance"]["fonts"], "css-vars");
        let colors = data["primary_colors"].as_array().unwrap();
        assert!(colors.iter().any(|c| c == "#1a2b3c"));
        assert!(colors.iter().any(|c| c == "#ff0000"));
        assert_eq!(data["fonts"]["headings"][0], "Inter");
        assert_eq!(data["fonts"]["body"][0], "Georgia");
        assert_eq!(data["social_links"]["github"], "https://github.com/example");
        assert_eq!(
            data["social_links"]["twitter"],
            "https://twitter.com/example"
        );
    }

    #[test]
    fn a_page_with_no_brand_sources_invents_nothing_but_the_conventional_favicon() {
        let data = brand("<html><body><p>nothing</p></body></html>", "https://e.com/");
        // The root favicon is the reference's documented last resort, and it is the only field
        // present: no name, mark, colour, font or social identity is guessed.
        assert_eq!(data["favicon_url"], "https://e.com/favicon.ico");
        for absent in [
            "name",
            "tagline",
            "description",
            "logo_url",
            "primary_colors",
            "fonts",
            "social_links",
        ] {
            assert!(data.get(absent).is_none(), "{absent} was invented: {data}");
        }
    }

    #[test]
    fn a_favicon_alone_does_not_become_a_logo() {
        let data = brand(
            r#"<html><head><link rel="icon" href="/f.ico"></head><body></body></html>"#,
            "https://e.com/",
        );
        assert!(data.get("logo_url").is_none());
        assert_eq!(data["favicon_url"], "https://e.com/f.ico");
    }
}
