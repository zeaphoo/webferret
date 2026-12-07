//! `extract mode=schema` with a known shape: Article, Recipe, Product, CodeSnippet, Paper,
//! EventListing and JobPosting.
//!
//! Strictly heuristic: JSON-LD first, then the page's own metadata and DOM. No JSON Schema, no
//! model, and no field invented to fill a shape — a field with no source is absent.
//!
//! `docs/spec/extract-modes.md` is the written form.

use std::sync::LazyLock;

use regex::Regex;
use scraper::{ElementRef, Html};
use serde_json::{Map, Value, json};

use crate::extract_modes::{
    collapse, find_node, meta, meta_any, resolve, sel, string_field, truncate,
};

/// The shapes this build knows. Order is the order a refusal lists them in.
pub const NAMES: &[&str] = &[
    "Article",
    "Recipe",
    "Product",
    "CodeSnippet",
    "Paper",
    "EventListing",
    "JobPosting",
];

/// The canonical spelling, case-insensitively, or `None` when the name is unknown.
pub fn canonical(name: &str) -> Option<&'static str> {
    NAMES
        .iter()
        .copied()
        .find(|known| known.eq_ignore_ascii_case(name.trim()))
}

/// Run one named-schema extraction.
///
/// `Ok(None)` is "the shape was understood and the page has none of it"; `Err` is an unknown name.
pub fn run(name: &str, html: &str, url: &str) -> Result<Option<Value>, String> {
    let Some(name) = canonical(name) else {
        return Err(format!(
            "unknown named_schema {name:?}; valid values: {}",
            NAMES.join(", ")
        ));
    };
    let doc = Html::parse_document(html);
    let jsonld = crate::extract_tool::jsonld_blocks(&doc);
    Ok(match name {
        "Article" => article(&doc, &jsonld, html, url),
        "Recipe" => recipe(&doc, &jsonld, url),
        "Product" => product(&doc, &jsonld, url),
        "CodeSnippet" => code_snippet(&doc, url),
        "Paper" => paper(&doc, &jsonld, url),
        "EventListing" => event_listing(&doc, &jsonld, url),
        "JobPosting" => job_posting(&doc, &jsonld),
        _ => None,
    })
}

fn text_of(element: &ElementRef<'_>) -> String {
    collapse(&element.text().collect::<Vec<_>>().join(" "))
}

fn strings(value: Option<&Value>) -> Vec<String> {
    fn one(value: &Value) -> Option<String> {
        match value {
            Value::String(text) => Some(collapse(text)).filter(|text| !text.is_empty()),
            Value::Number(number) => Some(number.to_string()),
            Value::Object(map) => map
                .get("name")
                .or_else(|| map.get("@value"))
                .and_then(Value::as_str)
                .map(collapse)
                .filter(|text| !text.is_empty()),
            Value::Array(items) => {
                let joined = items.iter().filter_map(one).collect::<Vec<_>>().join(", ");
                (!joined.is_empty()).then_some(joined)
            }
            _ => None,
        }
    }
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(one).collect(),
        Some(value) => one(value).into_iter().collect(),
        None => Vec::new(),
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn object_field<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
    node.get(key)
}

// ---------------------------------------------------------------- Article

fn article(doc: &Html, jsonld: &[Value], html: &str, url: &str) -> Option<Value> {
    let node = find_node(
        jsonld,
        &["article", "newsarticle", "blogposting", "techarticle"],
    );
    let metadata = crate::extract_tool::metadata(html);
    let title = node
        .and_then(|n| string_field(n, &["headline", "name"]))
        .or_else(|| metadata.title.clone());
    let body = node
        .and_then(|n| string_field(n, &["articleBody"]))
        .or_else(|| {
            let extracted = crate::extract::extract(html, url);
            Some(extracted.markdown).filter(|body| !body.trim().is_empty())
        });
    let title = title?;
    let mut out = Map::new();
    out.insert("title".into(), Value::String(truncate(&title, 400)));
    out.insert(
        "body".into(),
        Value::String(body.unwrap_or_default().chars().take(20_000).collect()),
    );
    out.insert("url".into(), Value::String(url.to_string()));
    if let Some(author) = node.and_then(author_names).or(metadata.author.clone()) {
        out.insert("author".into(), Value::String(author));
    }
    if let Some(date) = node
        .and_then(|n| string_field(n, &["datePublished", "dateModified"]))
        .or(metadata.date.clone())
    {
        out.insert("date".into(), Value::String(date));
    }
    if let Some(description) = node
        .and_then(|n| string_field(n, &["description"]))
        .or(metadata.description.clone())
    {
        out.insert(
            "description".into(),
            Value::String(truncate(&description, 400)),
        );
    }
    if let Some(language) = node
        .and_then(|n| string_field(n, &["inLanguage"]))
        .or_else(|| {
            sel("html[lang]")
                .and_then(|selector| doc.select(&selector).next())
                .and_then(|element| element.value().attr("lang"))
                .map(str::to_string)
        })
    {
        out.insert("language".into(), Value::String(language));
    }
    Some(Value::Object(out))
}

fn author_names(node: &Value) -> Option<String> {
    let names = strings(node.get("author"));
    (!names.is_empty()).then(|| names.join(", "))
}

// ---------------------------------------------------------------- Recipe

fn recipe(doc: &Html, jsonld: &[Value], _url: &str) -> Option<Value> {
    let node = find_node(jsonld, &["recipe"]);
    let name = node
        .and_then(|n| string_field(n, &["name"]))
        .or_else(|| first_heading(doc));
    let ingredients = node
        .map(|n| strings(n.get("recipeIngredient")))
        .filter(|items| !items.is_empty())
        .unwrap_or_else(|| list_after_heading(doc, &["ingredient", "ingredients"]));
    let instructions = node
        .map(|n| instruction_texts(n.get("recipeInstructions")))
        .filter(|items| !items.is_empty())
        .unwrap_or_else(|| {
            list_after_heading(
                doc,
                &["instruction", "instructions", "method", "directions"],
            )
        });
    let name = name?;
    if ingredients.is_empty() && instructions.is_empty() {
        return None;
    }
    let mut out = Map::new();
    out.insert("name".into(), Value::String(truncate(&name, 400)));
    out.insert("ingredients".into(), json!(ingredients));
    out.insert("instructions".into(), json!(instructions));
    if let Some(description) = node
        .and_then(|n| string_field(n, &["description"]))
        .or_else(|| meta_any(doc, &["og:description", "description"]))
    {
        out.insert(
            "description".into(),
            Value::String(truncate(&description, 400)),
        );
    }
    for (field, key) in [
        ("totalTime", "totalTime"),
        ("prepTime", "prepTime"),
        ("cookTime", "cookTime"),
    ] {
        if let Some(value) = node.and_then(|n| string_field(n, &[key])) {
            out.insert(field.into(), Value::String(value));
        }
    }
    if let Some(yield_) = node.and_then(|n| string_field(n, &["recipeYield"])) {
        out.insert("recipeYield".into(), Value::String(yield_));
    }
    if let Some(author) = node.and_then(author_names) {
        out.insert("author".into(), Value::String(author));
    }
    if let Some(date) = node.and_then(|n| string_field(n, &["datePublished"])) {
        out.insert("date".into(), Value::String(date));
    }
    Some(Value::Object(out))
}

fn instruction_texts(value: Option<&Value>) -> Vec<String> {
    fn visit(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => {
                let text = collapse(text);
                if !text.is_empty() {
                    out.push(text);
                }
            }
            Value::Array(items) => items.iter().for_each(|item| visit(item, out)),
            Value::Object(map) => {
                if let Some(text) = map.get("text").and_then(Value::as_str) {
                    let text = collapse(text);
                    if !text.is_empty() {
                        out.push(text);
                    }
                } else if let Some(items) = map.get("itemListElement") {
                    visit(items, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(value) = value {
        visit(value, &mut out);
    }
    out
}

fn first_heading(doc: &Html) -> Option<String> {
    let selector = sel("h1, h2")?;
    doc.select(&selector)
        .next()
        .map(|h| text_of(&h))
        .filter(|t| !t.is_empty())
}

/// List items under the first heading whose text contains one of `words`.
fn list_after_heading(doc: &Html, words: &[&str]) -> Vec<String> {
    let (Some(headings), Some(lists), Some(items)) =
        (sel("h1, h2, h3, h4"), sel("ul, ol"), sel("li"))
    else {
        return Vec::new();
    };
    let mut found = false;
    for element in doc.select(&headings) {
        let heading = text_of(&element).to_ascii_lowercase();
        if words.iter().any(|word| heading.contains(word)) {
            found = true;
        } else if found {
            break;
        }
        if !found {
            continue;
        }
        // The list is a sibling or an immediate child of the heading's container; take the next
        // list in document order that is not the heading itself.
        if let Some(list) = doc
            .select(&lists)
            .find(|list| !list.html().is_empty() && precedes(&element, list))
        {
            let collected: Vec<String> = list
                .select(&items)
                .map(|item| text_of(&item))
                .filter(|text| !text.is_empty())
                .take(100)
                .collect();
            if !collected.is_empty() {
                return collected;
            }
        }
    }
    Vec::new()
}

/// Whether `list` starts after `heading` in document order. `scraper` exposes no node order
/// comparison, so the check is by byte position in the serialized document: enough for the
/// heading-then-list pattern this heuristic exists for.
fn precedes(heading: &ElementRef<'_>, list: &ElementRef<'_>) -> bool {
    let root = heading
        .ancestors()
        .filter_map(ElementRef::wrap)
        .last()
        .map(|node| node.html())
        .unwrap_or_default();
    let heading_html = heading.html();
    match (root.find(&heading_html), root.find(&list.html())) {
        (Some(a), Some(b)) => b > a,
        _ => true,
    }
}

// ---------------------------------------------------------------- Product

fn product(doc: &Html, jsonld: &[Value], _url: &str) -> Option<Value> {
    let node = find_node(jsonld, &["product"]);
    let name = node
        .and_then(|n| string_field(n, &["name"]))
        .or_else(|| meta_any(doc, &["og:title", "twitter:title", "title"]))
        .or_else(|| first_heading(doc));
    let name = name?;
    let mut out = Map::new();
    out.insert("name".into(), Value::String(truncate(&name, 400)));

    if let Some(description) = node
        .and_then(|n| string_field(n, &["description"]))
        .or_else(|| meta_any(doc, &["og:description", "description"]))
    {
        out.insert(
            "description".into(),
            Value::String(truncate(&description, 400)),
        );
    }
    if let Some(brand) = node.and_then(|n| {
        object_field(n, "brand").and_then(|brand| match brand {
            Value::String(name) => Some(name.clone()),
            Value::Object(_) => string_field(brand, &["name"]),
            _ => None,
        })
    }) {
        out.insert("brand".into(), Value::String(brand));
    }
    let offers = node.and_then(|n| n.get("offers"));
    let amount = offers.and_then(|o| number(o.get("price")).or_else(|| number(o.get("lowPrice"))));
    let currency = offers.and_then(|o| string_field(o, &["priceCurrency"]));
    let amount = amount.or_else(|| {
        sel("[itemprop=\"price\"]")
            .and_then(|selector| doc.select(&selector).next())
            .and_then(|element| {
                element
                    .value()
                    .attr("content")
                    .and_then(|value| value.trim().parse().ok())
            })
    });
    let currency = currency.or_else(|| {
        meta(doc, "product:price:currency").or_else(|| {
            sel("[itemprop=\"priceCurrency\"]")
                .and_then(|selector| doc.select(&selector).next())
                .and_then(|element| element.value().attr("content").map(str::to_string))
        })
    });
    if let (Some(amount), Some(currency)) = (amount, currency) {
        out.insert(
            "price".into(),
            json!({ "amount": amount, "currency": currency }),
        );
    }
    if let Some(sku) = node.and_then(|n| string_field(n, &["sku", "mpn"])) {
        out.insert("sku".into(), Value::String(sku));
    }
    if let Some(rating) = node.and_then(|n| n.get("aggregateRating")) {
        let value = number(rating.get("ratingValue"));
        let count = number(rating.get("reviewCount")).or_else(|| number(rating.get("ratingCount")));
        if let (Some(value), Some(count)) = (value, count) {
            out.insert("rating".into(), json!({ "value": value, "count": count }));
        }
    }
    if let Some(image) = node
        .and_then(|n| crate::extract_modes::image_field(n, &["image"]))
        .or_else(|| meta_any(doc, &["og:image", "twitter:image"]))
        && let Some(image) = resolve(None, &image).or(Some(image))
    {
        out.insert("image".into(), Value::String(image));
    }
    Some(Value::Object(out))
}

// ---------------------------------------------------------------- CodeSnippet

fn code_snippet(doc: &Html, url: &str) -> Option<Value> {
    // Read the `code` element when there is one: its class carries the language. A bare `pre`
    // is the fallback, and it is a separate pass because `pre` precedes its own `code` in
    // document order and would otherwise win.
    let mut elements: Vec<ElementRef<'_>> = sel("pre > code, pre code")
        .map(|selector| doc.select(&selector).collect())
        .unwrap_or_default();
    if elements.is_empty() {
        elements = sel("pre")
            .map(|selector| doc.select(&selector).collect())
            .unwrap_or_default();
    }
    let mut best: Option<(String, Option<String>, Option<String>)> = None;
    for element in elements {
        let code = element.text().collect::<Vec<_>>().join("");
        let code = code.trim();
        if code.chars().count() < 30 {
            continue;
        }
        let language = element
            .value()
            .attr("data-lang")
            .or_else(|| {
                element
                    .value()
                    .attr("class")
                    .and_then(|classes| {
                        classes
                            .split_whitespace()
                            .find(|c| c.starts_with("language-") || c.starts_with("lang-"))
                    })
                    .map(|class| class.split_once('-').map(|(_, rest)| rest).unwrap_or(class))
            })
            .map(str::to_string);
        let filename = element
            .value()
            .attr("data-filename")
            .or_else(|| element.value().attr("data-file"))
            .map(str::to_string)
            .or_else(|| enclosing_figcaption(doc, &element));
        best = Some((code.to_string(), language, filename));
        break;
    }
    let (code, language, filename) = best?;
    let mut out = Map::new();
    out.insert(
        "code".into(),
        Value::String(code.chars().take(20_000).collect()),
    );
    out.insert("url".into(), Value::String(url.to_string()));
    if let Some(language) = language {
        out.insert("language".into(), Value::String(language));
    }
    if let Some(filename) = filename {
        out.insert("filename".into(), Value::String(truncate(&filename, 200)));
    }
    if let Some(description) =
        meta_any(doc, &["og:description", "description"]).or_else(|| first_heading(doc))
    {
        out.insert(
            "description".into(),
            Value::String(truncate(&description, 400)),
        );
    }
    Some(Value::Object(out))
}

fn enclosing_figcaption(doc: &Html, code: &ElementRef<'_>) -> Option<String> {
    let figures = sel("figure")?;
    let code_html = code.html();
    for figure in doc.select(&figures) {
        if !figure.html().contains(&code_html) {
            continue;
        }
        if let Some(caption) =
            sel("figcaption").and_then(|selector| figure.select(&selector).next())
        {
            let text = text_of(&caption);
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

// ---------------------------------------------------------------- Paper

fn paper(doc: &Html, jsonld: &[Value], url: &str) -> Option<Value> {
    let node = find_node(jsonld, &["scholarlyarticle", "article", "creativework"]);
    let title = node
        .and_then(|n| string_field(n, &["headline", "name"]))
        .or_else(|| meta_any(doc, &["citation_title", "og:title", "title"]));
    let title = title?;
    let authors = node
        .map(|n| strings(n.get("author")))
        .filter(|authors| !authors.is_empty())
        .unwrap_or_else(|| meta_all(doc, "citation_author"));
    let abstract_ = node
        .and_then(|n| string_field(n, &["abstract", "description"]))
        .or_else(|| meta_any(doc, &["description", "og:description", "citation_abstract"]))
        .unwrap_or_default();
    let mut out = Map::new();
    out.insert("title".into(), Value::String(truncate(&title, 400)));
    out.insert("authors".into(), json!(authors));
    out.insert("abstract".into(), Value::String(truncate(&abstract_, 4000)));
    if let Some(date) = node
        .and_then(|n| string_field(n, &["datePublished"]))
        .or_else(|| meta_any(doc, &["citation_publication_date", "citation_date"]))
    {
        out.insert("publishedDate".into(), Value::String(date));
    }
    let doi = node
        .and_then(doi_from_node)
        .or_else(|| meta_any(doc, &["citation_doi", "doi"]));
    if let Some(doi) = doi {
        out.insert("doi".into(), Value::String(doi));
    }
    if let Some(arxiv) = arxiv_id(url)
        .or_else(|| meta_any(doc, &["citation_arxiv_id"]))
        .or_else(|| node.and_then(|n| string_field(n, &["arxivId"])))
    {
        out.insert("arxivId".into(), Value::String(arxiv));
    }
    Some(Value::Object(out))
}

fn doi_from_node(node: &Value) -> Option<String> {
    if let Some(doi) = string_field(node, &["doi"]) {
        return Some(doi);
    }
    match node.get("identifier") {
        Some(Value::String(identifier)) => Some(identifier.clone()),
        Some(Value::Object(map)) => map
            .get("value")
            .or_else(|| map.get("@value"))
            .and_then(Value::as_str)
            .map(str::to_string),
        Some(Value::Array(items)) => items.iter().find_map(|item| match item {
            Value::String(text) => Some(text.clone()),
            Value::Object(map) => map.get("value").and_then(Value::as_str).map(str::to_string),
            _ => None,
        }),
        _ => None,
    }
}

fn arxiv_id(url: &str) -> Option<String> {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)arxiv\.org/(?:abs|pdf)/(\d{4}\.\d{4,5})").expect("a literal")
    });
    PATTERN
        .captures(url)
        .map(|captures| captures[1].to_string())
}

fn meta_all(doc: &Html, name: &str) -> Vec<String> {
    let Some(selector) = sel(&format!("meta[name=\"{name}\"], meta[property=\"{name}\"]")) else {
        return Vec::new();
    };
    doc.select(&selector)
        .filter_map(|element| element.value().attr("content"))
        .map(collapse)
        .filter(|value| !value.is_empty())
        .collect()
}

// ---------------------------------------------------------------- EventListing

fn event_listing(doc: &Html, jsonld: &[Value], url: &str) -> Option<Value> {
    let node = find_node(jsonld, &["event"]);
    let name = node
        .and_then(|n| string_field(n, &["name"]))
        .or_else(|| meta_any(doc, &["og:title", "twitter:title", "title"]));
    let start = node
        .and_then(|n| string_field(n, &["startDate"]))
        .or_else(|| itemprop(doc, "startDate"));
    let (Some(name), Some(start)) = (name, start) else {
        return None;
    };
    let mut out = Map::new();
    out.insert("name".into(), Value::String(truncate(&name, 400)));
    out.insert("startDate".into(), Value::String(start));
    out.insert("url".into(), Value::String(url.to_string()));
    if let Some(end) = node
        .and_then(|n| string_field(n, &["endDate"]))
        .or_else(|| itemprop(doc, "endDate"))
    {
        out.insert("endDate".into(), Value::String(end));
    }
    if let Some(location) = node.and_then(|n| {
        n.get("location").and_then(|location| match location {
            Value::String(text) => Some(text.clone()),
            Value::Object(_) => string_field(location, &["name"]).or_else(|| {
                location.get("address").and_then(|address| match address {
                    Value::String(text) => Some(text.clone()),
                    Value::Object(_) => string_field(address, &["streetAddress", "name"]),
                    _ => None,
                })
            }),
            _ => None,
        })
    }) {
        out.insert("location".into(), Value::String(truncate(&location, 400)));
    }
    if let Some(description) = node
        .and_then(|n| string_field(n, &["description"]))
        .or_else(|| meta_any(doc, &["og:description", "description"]))
    {
        out.insert(
            "description".into(),
            Value::String(truncate(&description, 400)),
        );
    }
    Some(Value::Object(out))
}

// ---------------------------------------------------------------- JobPosting

fn job_posting(doc: &Html, jsonld: &[Value]) -> Option<Value> {
    let node = find_node(jsonld, &["jobposting"]);
    let title = node
        .and_then(|n| string_field(n, &["title", "name"]))
        .or_else(|| meta_any(doc, &["og:title", "twitter:title", "title"]));
    let title = title?;
    let mut out = Map::new();
    out.insert("title".into(), Value::String(truncate(&title, 400)));
    if let Some(organization) = node.and_then(|n| {
        n.get("hiringOrganization")
            .and_then(|organization| match organization {
                Value::String(name) => Some(name.clone()),
                Value::Object(_) => string_field(organization, &["name"]),
                _ => None,
            })
    }) {
        out.insert("hiringOrganization".into(), Value::String(organization));
    }
    if let Some(location) = node.and_then(|n| {
        n.get("jobLocation").and_then(|location| match location {
            Value::String(text) => Some(text.clone()),
            Value::Object(_) => string_field(location, &["name"]).or_else(|| {
                location.get("address").and_then(|address| match address {
                    Value::String(text) => Some(text.clone()),
                    Value::Object(_) => {
                        string_field(address, &["addressLocality", "addressRegion"])
                    }
                    _ => None,
                })
            }),
            Value::Array(items) => items.first().and_then(|item| match item {
                Value::String(text) => Some(text.clone()),
                Value::Object(_) => string_field(item, &["name"]),
                _ => None,
            }),
            _ => None,
        })
    }) {
        out.insert(
            "jobLocation".into(),
            Value::String(truncate(&location, 400)),
        );
    }
    if let Some(date) = node.and_then(|n| string_field(n, &["datePosted"])) {
        out.insert("datePosted".into(), Value::String(date));
    }
    if let Some(date) = node.and_then(|n| string_field(n, &["validThrough"])) {
        out.insert("validThrough".into(), Value::String(date));
    }
    if let Some(employment) = node.and_then(|n| {
        let value = n.get("employmentType")?;
        let joined = strings(Some(value)).join(", ");
        (!joined.is_empty()).then_some(joined)
    }) {
        out.insert("employmentType".into(), Value::String(employment));
    }
    if let Some(salary) = node.and_then(|n| n.get("baseSalary")).and_then(salary_text) {
        out.insert("baseSalary".into(), Value::String(salary));
    }
    if let Some(description) = node
        .and_then(|n| string_field(n, &["description"]))
        .or_else(|| meta_any(doc, &["og:description", "description"]))
    {
        out.insert(
            "description".into(),
            Value::String(truncate(&description, 4000)),
        );
    }
    Some(Value::Object(out))
}

fn salary_text(salary: &Value) -> Option<String> {
    match salary {
        Value::String(text) => Some(collapse(text)).filter(|text| !text.is_empty()),
        Value::Number(number) => Some(number.to_string()),
        Value::Object(map) => {
            let value = map.get("value").unwrap_or(salary);
            match value {
                Value::Object(inner) => {
                    let amount = inner
                        .get("value")
                        .and_then(Value::as_f64)
                        .map(|value| value.to_string())
                        .or_else(|| string_field(value, &["value"]));
                    let currency = string_field(value, &["currency"]).unwrap_or_default();
                    amount.map(|amount| {
                        if currency.is_empty() {
                            amount
                        } else {
                            format!("{amount} {currency}")
                        }
                    })
                }
                Value::Number(number) => Some(number.to_string()),
                Value::String(text) => Some(collapse(text)).filter(|text| !text.is_empty()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn itemprop(doc: &Html, name: &str) -> Option<String> {
    let selector = sel(&format!("[itemprop=\"{name}\"]"))?;
    doc.select(&selector).next().and_then(|element| {
        element
            .value()
            .attr("content")
            .or_else(|| element.value().attr("datetime"))
            .map(collapse)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                let text = text_of(&element);
                (!text.is_empty()).then_some(text)
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_name_is_refused_with_the_valid_list() {
        let error = run("Widget", "<html></html>", "https://e.com").unwrap_err();
        assert!(error.contains("unknown named_schema"), "{error}");
        assert!(error.contains("Article"), "{error}");
        assert_eq!(canonical("article"), Some("Article"));
        assert_eq!(canonical("  JobPosting "), Some("JobPosting"));
    }

    #[test]
    fn an_article_prefers_jsonld_and_falls_back_to_metadata() {
        let html = r#"<html><head>
            <meta name="author" content="Meta Author">
            <meta property="article:published_time" content="2026-01-02">
            <script type="application/ld+json">{"@type":"NewsArticle","headline":"Headline","author":{"name":"LD Author"},"articleBody":"Body text."}</script>
            </head><body><article><p>p</p></article></body></html>"#;
        let value = run("Article", html, "https://e.com/a").unwrap().unwrap();
        assert_eq!(value["title"], "Headline");
        assert_eq!(value["body"], "Body text.");
        assert_eq!(value["author"], "LD Author");
        assert_eq!(value["date"], "2026-01-02");
    }

    #[test]
    fn a_recipe_reads_ingredients_and_howto_steps() {
        let html = r#"<html><head><script type="application/ld+json">{
            "@type":"Recipe","name":"Soup","recipeIngredient":["water","salt"],
            "recipeInstructions":[{"@type":"HowToStep","text":"Boil."},{"@type":"HowToStep","text":"Serve."}],
            "totalTime":"PT10M","recipeYield":"2"
        }</script></head><body></body></html>"#;
        let value = run("Recipe", html, "https://e.com/r").unwrap().unwrap();
        assert_eq!(value["name"], "Soup");
        assert_eq!(value["ingredients"], json!(["water", "salt"]));
        assert_eq!(value["instructions"], json!(["Boil.", "Serve."]));
        assert_eq!(value["totalTime"], "PT10M");
    }

    #[test]
    fn a_recipe_can_fall_back_to_headings_and_lists() {
        let html = r#"<html><body>
            <h1>Pancakes</h1>
            <h2>Ingredients</h2><ul><li>flour</li><li>milk</li></ul>
            <h2>Instructions</h2><ol><li>Mix.</li><li>Fry.</li></ol>
        </body></html>"#;
        let value = run("Recipe", html, "https://e.com/r").unwrap().unwrap();
        assert_eq!(value["name"], "Pancakes");
        assert_eq!(value["ingredients"], json!(["flour", "milk"]));
        assert_eq!(value["instructions"], json!(["Mix.", "Fry."]));
    }

    #[test]
    fn a_product_reports_price_only_with_a_currency() {
        let html = r#"<html><head><script type="application/ld+json">{
            "@type":"Product","name":"Widget","brand":{"name":"Acme"},
            "offers":{"@type":"Offer","price":"19.99","priceCurrency":"USD"},
            "aggregateRating":{"ratingValue":"4.5","reviewCount":"12"},
            "sku":"W-1"
        }</script></head><body></body></html>"#;
        let value = run("Product", html, "https://e.com/p").unwrap().unwrap();
        assert_eq!(value["name"], "Widget");
        assert_eq!(value["brand"], "Acme");
        assert_eq!(value["price"], json!({"amount": 19.99, "currency": "USD"}));
        assert_eq!(value["rating"], json!({"value": 4.5, "count": 12.0}));
        assert_eq!(value["sku"], "W-1");
    }

    #[test]
    fn a_code_snippet_needs_enough_code_and_reads_its_language() {
        let short = "<html><body><pre><code>tiny</code></pre></body></html>";
        assert!(
            run("CodeSnippet", short, "https://e.com")
                .unwrap()
                .is_none()
        );
        let html = r#"<html><body><figure><figcaption>main.rs</figcaption>
            <pre><code class="language-rust">fn main() { println!("a long enough snippet of code"); }</code></pre>
            </figure></body></html>"#;
        let value = run("CodeSnippet", html, "https://e.com/c")
            .unwrap()
            .unwrap();
        assert_eq!(value["language"], "rust");
        assert_eq!(value["filename"], "main.rs");
        assert!(value["code"].as_str().unwrap().contains("fn main"));
    }

    #[test]
    fn a_paper_reads_citation_meta_and_an_arxiv_id() {
        let html = r#"<html><head>
            <meta name="citation_title" content="A Paper">
            <meta name="citation_author" content="Ada">
            <meta name="citation_author" content="Grace">
            <meta name="citation_publication_date" content="2024-01-01">
            <meta name="citation_doi" content="10.1000/xyz">
            </head><body></body></html>"#;
        let value = run("Paper", html, "https://arxiv.org/abs/2401.12345")
            .unwrap()
            .unwrap();
        assert_eq!(value["title"], "A Paper");
        assert_eq!(value["authors"], json!(["Ada", "Grace"]));
        assert_eq!(value["doi"], "10.1000/xyz");
        assert_eq!(value["arxivId"], "2401.12345");
    }

    #[test]
    fn an_event_needs_a_name_and_a_start() {
        let html = r#"<html><head><script type="application/ld+json">{
            "@type":"Event","name":"Launch","startDate":"2026-06-01T10:00:00Z",
            "location":{"name":"Hall"},"description":"Come along."
        }</script></head><body></body></html>"#;
        let value = run("EventListing", html, "https://e.com/e")
            .unwrap()
            .unwrap();
        assert_eq!(value["name"], "Launch");
        assert_eq!(value["startDate"], "2026-06-01T10:00:00Z");
        assert_eq!(value["location"], "Hall");

        let missing = run(
            "EventListing",
            "<html><body></body></html>",
            "https://e.com",
        )
        .unwrap();
        assert!(missing.is_none());
    }

    #[test]
    fn a_job_posting_reads_salary_and_employment_type() {
        let html = r#"<html><head><script type="application/ld+json">{
            "@type":"JobPosting","title":"Engineer",
            "hiringOrganization":{"name":"Acme"},
            "jobLocation":{"address":{"addressLocality":"Berlin"}},
            "employmentType":["FULL_TIME","PART_TIME"],
            "baseSalary":{"value":{"value":100000,"currency":"EUR"}},
            "datePosted":"2026-01-01"
        }</script></head><body></body></html>"#;
        let value = run("JobPosting", html, "https://e.com/j").unwrap().unwrap();
        assert_eq!(value["title"], "Engineer");
        assert_eq!(value["hiringOrganization"], "Acme");
        assert_eq!(value["jobLocation"], "Berlin");
        assert_eq!(value["employmentType"], "FULL_TIME, PART_TIME");
        assert_eq!(value["baseSalary"], "100000 EUR");
    }
}
