//! The `extract` tool: structured data out of a page, by mode.
//!
//! Behaviour is specified in `docs/spec/extract-modes.md` and pinned by the eight captures in
//! `testdata/snapshots/extract/`. Three modes are implemented — `metadata`, `selector`, `tables` — and
//! three are recognised and refused **by name**, because a `schema` call answered with metadata is
//! worse than one that says it cannot: a caller parsing against its own schema would get a document
//! that validates nowhere and explains nothing.
//!
//! # Why `data` is `serde_json::Value`
//!
//! It is a union of five shapes chosen by the sibling `mode`: a string, an array of strings, an array
//! of tables, a metadata object. There is no discriminator inside it, so a Rust enum would have to
//! guess from presence and a struct would be wrong for most of them. The typed constructors live here
//! ([`Metadata`], [`Table`]) and are serialised into it.
//!
//! # Two things worth knowing before reading the code
//!
//! * **A CSS selector is expensive to parse and cheap to use.** Every one is parsed once per call and
//!   passed around; the previous shape re-parsed `"table"` once per cell of every row, which is a
//!   parser call inside a loop inside a loop.
//! * **Rejecting a table is a decision with a reason.** The layout defences are an enumerated set of
//!   rejections rather than conditions scattered through the extraction, so the list in the spec and
//!   the list in the code cannot drift apart.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use ferret_core::ExtractMode;
use ferret_core::extract::ExtractOutput;

/// What `extract` was asked for.
#[derive(Debug, Clone, Default)]
pub struct ExtractRequest {
    pub url: String,
    pub mode: ExtractMode,
    pub css_selector: Option<String>,
    pub multiple: bool,
    /// One of the known shapes, for `mode: schema`. Strictly heuristic: no JSON Schema and no
    /// model. See `named_schema.rs`.
    pub named_schema: Option<String>,
}

impl ExtractRequest {
    pub fn metadata(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            mode: ExtractMode::Metadata,
            ..Default::default()
        }
    }
}

/// The metadata a page advertises about itself.
///
/// Every field is optional because every field is genuinely absent on some pages. `None` means the
/// key is **omitted**, not `null`: a caller distinguishing "no author" from "empty author" is worse
/// off with `null` than with nothing at all.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Metadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keywords: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub og_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub og_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canonical_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jsonld: Option<Vec<Value>>,
}

/// One extracted grid. `rows` are keyed by header name, which is why they are maps rather than
/// structs: the page decides its own column names.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Table {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    pub headers: Vec<String>,
    pub rows: Vec<Map<String, Value>>,
}

/// The outcome of one extraction, before it is shaped for the wire.
#[derive(Debug, Clone, PartialEq)]
pub enum Extracted {
    Metadata(Metadata),
    Selector(Vec<String>),
    Tables(Vec<Table>),
    /// A structured, brand or named-schema answer: an object whose shape the mode decides.
    Json(Value),
    /// Nothing to return, with the sentence saying why.
    Nothing(String),
}

impl Extracted {
    /// The mode this result came from, as a name. Colocated with the enum so a new variant cannot
    /// be added without this match being looked at.
    pub fn kind(&self) -> &'static str {
        match self {
            Extracted::Metadata(_) => "a metadata result",
            Extracted::Selector(_) => "a selector result",
            Extracted::Tables(_) => "a tables result",
            Extracted::Json(_) => "a structured result",
            Extracted::Nothing(_) => "nothing",
        }
    }

    /// The `data` value and the optional `error` the reference pairs with it.
    pub fn into_data(self) -> (Value, Option<String>) {
        match self {
            Self::Metadata(metadata) => {
                (serde_json::to_value(metadata).unwrap_or(Value::Null), None)
            }
            Self::Selector(items) => (
                // One match answers a string, not an array: the common case — grab one heading, one
                // price — should not require indexing. This is the one payload whose type depends on
                // the page rather than on the request, and the captures pin it.
                if items.len() == 1 {
                    Value::String(items.into_iter().next().unwrap_or_default())
                } else {
                    serde_json::to_value(items).unwrap_or(Value::Array(Vec::new()))
                },
                None,
            ),
            Self::Tables(tables) => (serde_json::to_value(tables).unwrap_or(Value::Null), None),
            Self::Json(value) => (value, None),
            // `{}`, not `null`: an empty object keeps `data`'s type stable for a caller that reads it
            // before reading `error`.
            Self::Nothing(message) => (Value::Object(Map::new()), Some(message)),
        }
    }
}

/// Shape one extraction for the wire.
pub fn output(request: &ExtractRequest, extracted: Extracted, elapsed_ms: u64) -> ExtractOutput {
    output_for(request, extracted, elapsed_ms, &request.url)
}

/// The same, with the URL the page was actually read from — which a redirect makes different from
/// the one requested.
pub fn output_for(
    request: &ExtractRequest,
    extracted: Extracted,
    elapsed_ms: u64,
    source_url: &str,
) -> ExtractOutput {
    let (data, error) = extracted.into_data();
    ExtractOutput {
        data,
        mode: request.mode,
        source_url: Some(source_url.to_string()),
        error,
        response_time_ms: Some(elapsed_ms),
        truncated: None,
        warnings: None,
    }
}

/// Cut an extracted `data` value to a token budget, in place.
///
/// Returns true when something was cut. The strategy is shape-aware because the shapes are:
///
/// * an array of tables — trailing rows are dropped, so a table that fits keeps its headers;
/// * an array of selector matches — trailing matches are dropped;
/// * one selector match, or a string — the text is truncated at a boundary;
/// * a metadata object — trailing JSON-LD blocks are dropped, because they are the only
///   unbounded member of that shape.
///
/// A shape with nothing droppable is left alone and still reports `true`, because the caller's
/// budget was not met; the handler turns that into a notice rather than pretending the data fits.
pub fn apply_budget(data: &mut Value, max_tokens: usize) -> bool {
    use ferret_core::tokens::{count_tokens, truncate_by_tokens};

    let measured = |data: &Value| count_tokens(&data.to_string());
    if measured(data) <= max_tokens {
        return false;
    }

    for _ in 0..10_000 {
        if measured(data) <= max_tokens {
            return true;
        }
        match data {
            Value::Array(items) => {
                // A table row is the smallest droppable unit when the array holds tables.
                let mut dropped = false;
                for table in items.iter_mut().rev() {
                    if let Some(rows) = table.get_mut("rows").and_then(Value::as_array_mut)
                        && !rows.is_empty()
                    {
                        rows.pop();
                        dropped = true;
                        break;
                    }
                }
                if dropped {
                    continue;
                }
                if items.pop().is_none() {
                    return true;
                }
            }
            Value::String(text) => {
                *text = truncate_by_tokens(text, max_tokens);
                return true;
            }
            Value::Object(map) => {
                let mut dropped = false;
                for key in ["jsonld", "keywords"] {
                    if let Some(array) = map.get_mut(key).and_then(Value::as_array_mut)
                        && array.pop().is_some()
                    {
                        dropped = true;
                        break;
                    }
                }
                if !dropped {
                    return true;
                }
            }
            _ => return true,
        }
    }
    true
}

/// The modes this build does not implement, each naming itself and what does work.
pub fn unimplemented_notice(mode: ExtractMode) -> Option<&'static str> {
    match mode {
        // The known-shape spelling of `schema` is handled before this is consulted.
        ExtractMode::Schema => Some(
            "mode=schema with a caller-supplied JSON Schema is not implemented in this build. \
             Pass named_schema (Article, Recipe, Product, CodeSnippet, Paper, EventListing or \
             JobPosting), or use mode=metadata, mode=tables, mode=structured, mode=brand or \
             mode=site.",
        ),
        _ => None,
    }
}

// ---------------------------------------------------------------- selectors, parsed once

/// The selectors one extraction needs, parsed once.
///
/// Parsing is the expensive half of using a CSS selector, and the table path walks every descendant
/// of every row. A `None` here means the selector failed to parse, which for the fixed ones below
/// would be a bug in this file rather than anything a page did.
struct Css {
    table: scraper::Selector,
    row: scraper::Selector,
    caption: scraper::Selector,
}

impl Css {
    fn new() -> Option<Self> {
        Some(Self {
            table: scraper::Selector::parse("table").ok()?,
            row: scraper::Selector::parse("tr").ok()?,
            caption: scraper::Selector::parse("caption").ok()?,
        })
    }
}

fn parse(css: &str) -> Option<scraper::Selector> {
    scraper::Selector::parse(css).ok()
}

fn element_text(element: &scraper::ElementRef<'_>) -> String {
    element.text().collect::<String>().trim().to_string()
}

// ---------------------------------------------------------------- metadata

/// A metadata field and the `<meta>` names it may come from, in order of preference.
///
/// The fallback chains are data rather than statements because they are the part a reader needs to
/// check: a page that ships only `twitter:image` has an image, and a reader that knows only
/// `og:image` reports none.
enum Source {
    /// A `<meta>` element, matched on `name` or `property`.
    Meta(&'static [&'static str]),
    /// A CSS selector's text content.
    Text(&'static str),
    /// A CSS selector's attribute.
    Attr(&'static str, &'static str),
}

const DESCRIPTION: &[&str] = &["description", "og:description", "twitter:description"];
const DATE: &[&str] = &["date", "article:published_time"];
const IMAGE: &[&str] = &[
    "og:image",
    "og:image:secure_url",
    "twitter:image",
    "twitter:image:src",
];
const OG_TYPE: &[&str] = &["og:type", "twitter:card"];

/// Read the metadata a page advertises.
pub fn metadata(html: &str) -> Metadata {
    let doc = scraper::Html::parse_document(html);
    let mut out = Metadata {
        title: Source::Text("title").resolve(&doc),
        description: Source::Meta(DESCRIPTION).resolve(&doc),
        author: Source::Meta(&["author"]).resolve(&doc),
        date: Source::Meta(DATE).resolve(&doc),
        keywords: Source::Meta(&["keywords"]).resolve(&doc).map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|keyword| !keyword.is_empty())
                .map(str::to_string)
                .collect()
        }),
        og_image: Source::Meta(IMAGE).resolve(&doc),
        og_type: Source::Meta(OG_TYPE).resolve(&doc),
        canonical_url: Source::Attr("link[rel=\"canonical\"]", "href").resolve(&doc),
        jsonld: None,
    };
    let jsonld = jsonld_blocks(&doc);
    if !jsonld.is_empty() {
        out.jsonld = Some(jsonld);
    }
    out
}

impl Source {
    fn resolve(&self, doc: &scraper::Html) -> Option<String> {
        match self {
            Self::Meta(names) => names.iter().find_map(|name| meta_content(doc, name)),
            Self::Text(css) => {
                let selector = parse(css)?;
                doc.select(&selector)
                    .next()
                    .map(|element| element_text(&element))
                    .filter(|text| !text.is_empty())
            }
            Self::Attr(css, attr) => {
                let selector = parse(css)?;
                doc.select(&selector)
                    .next()
                    .and_then(|element| element.value().attr(attr))
                    .map(str::to_string)
                    .filter(|value| !value.is_empty())
            }
        }
    }
}

/// Every `<meta>` carrying `content` for `name`, matched on `name` **or** `property`.
///
/// Both spellings are in the wild for the same key, and a page using the "wrong" one is not a page
/// without metadata.
fn meta_content(doc: &scraper::Html, name: &str) -> Option<String> {
    let selector = parse(&format!("meta[name=\"{name}\"], meta[property=\"{name}\"]"))?;
    doc.select(&selector)
        .next()
        .and_then(|element| element.value().attr("content"))
        // Trimmed, and whitespace-only treated as absent: an attribute holding two spaces says the
        // same thing as a missing attribute, and "absent means absent" is this mode's rule.
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// JSON-LD blocks, flattened out of arrays and `@graph` wrappers.
///
/// A block that is not valid JSON is **skipped**, and the others still contribute: pages in the wild
/// carry broken JSON-LD, and losing the good blocks because of one bad one is the wrong trade.
pub fn jsonld_blocks(doc: &scraper::Html) -> Vec<Value> {
    let Some(selector) = parse("script[type=\"application/ld+json\"]") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for script in doc.select(&selector) {
        let text = script.text().collect::<String>();
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(text) {
            Ok(Value::Array(items)) => out.extend(items),
            Ok(value) => match value.get("@graph").and_then(Value::as_array) {
                Some(graph) => out.extend(graph.iter().cloned()),
                None => out.push(value),
            },
            Err(_) => continue,
        }
    }
    out
}

// ---------------------------------------------------------------- selector

/// CSS selection: one element's text, or every matching element's.
pub fn selector(html: &str, css: &str, multiple: bool) -> Extracted {
    let doc = scraper::Html::parse_document(html);
    let Some(selector) = parse(css) else {
        // An unparseable selector is an error, not an empty result: "no matches" would send the
        // caller looking at the page instead of at their selector.
        return Extracted::Nothing(format!("invalid CSS selector: {css}"));
    };
    let texts: Vec<String> = doc.select(&selector).map(|el| element_text(&el)).collect();
    if multiple {
        return Extracted::Selector(texts);
    }
    Extracted::Selector(texts.into_iter().take(1).collect())
}

// ---------------------------------------------------------------- tables

/// Class tokens that mark a table as page furniture rather than data.
///
/// Measured, not guessed: extracting tables from a wiki page without this returns the navigation
/// box's cells — "Cite this page | Wikidata item" — instead of the article's tables.
const CHROME_CLASS_TOKENS: &[&str] = &[
    "navbox",
    "infobox",
    "infobox-data-row-only",
    "sidebar",
    "metadata",
    "sistersitebox",
    "mw-collapsible",
];

/// A cell longer than this, alone in its table, is prose in a layout wrapper.
const RUN_ON_CELL_LEN: usize = 120;

/// Why a `<table>` was not returned as data.
///
/// An enumeration rather than a set of conditions scattered through the extraction: the spec's list
/// of defences and this list are the same list, and a new defence has to be a new variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rejection {
    /// Navigation or presentation markup.
    Chrome,
    /// One column of long run-on prose.
    RunOnProse,
    /// Every row exists only to position a nested table.
    WrapsNestedTable,
    /// A header-only shell around a real table.
    EmptyRows,
}

/// Every table on the page, chrome and layout wrappers removed.
pub fn tables(html: &str) -> Extracted {
    let found = table_list(html);
    if found.is_empty() {
        return Extracted::Nothing(NO_TABLES.to_string());
    }
    Extracted::Tables(found)
}

/// The same tables, as data, for a mode that composes several shapes.
pub fn table_list(html: &str) -> Vec<Table> {
    let doc = scraper::Html::parse_document(html);
    let Some(css) = Css::new() else {
        return Vec::new();
    };
    doc.select(&css.table)
        .filter_map(|table| extract_table(&table, &css))
        .collect()
}

/// The sentence a page with no usable table gets. Pinned by two captures.
const NO_TABLES: &str = "No tables found on page";

fn is_chrome(table: &scraper::ElementRef<'_>) -> bool {
    let value = table.value();
    let role = value.attr("role").unwrap_or("").to_ascii_lowercase();
    if role == "navigation" || role == "presentation" {
        return true;
    }
    let class = value.attr("class").unwrap_or("").to_ascii_lowercase();
    if class.is_empty() {
        return false;
    }
    class
        .split_whitespace()
        .any(|token| CHROME_CLASS_TOKENS.contains(&token))
}

/// Extract one table, or explain why it is not data.
fn extract_table(table: &scraper::ElementRef<'_>, css: &Css) -> Option<Table> {
    match classify(table, css) {
        Ok(()) => {}
        Err(_rejection) => {
            // The reason exists for the reader and for tests; the wire has no field for it, because
            // a page with three tables of which one is navigation has *one* answer and not three.
            return None;
        }
    }

    let caption = table
        .select(&css.caption)
        .next()
        .map(|c| element_text(&c))
        .filter(|text| !text.is_empty());

    let own_rows = own_rows(table, css);
    let (headers, body_rows) = headers_and_body(table, &own_rows);

    let mut rows = Vec::new();
    for row in &body_rows {
        let cells = direct_cells(row);
        let mut object = Map::new();
        for (index, header) in headers.iter().enumerate() {
            let text = cells.get(index).map(element_text).unwrap_or_default();
            object.insert(header.clone(), Value::String(text));
        }
        rows.push(object);
    }

    Some(Table {
        caption,
        headers,
        rows,
    })
}

/// Run the layout defences for one table.
///
/// Order matters only for which reason is reported; all of them mean "not data".
fn classify(table: &scraper::ElementRef<'_>, css: &Css) -> Result<(), Rejection> {
    if is_chrome(table) {
        return Err(Rejection::Chrome);
    }

    let own_rows = own_rows(table, css);
    let (headers, body_rows) = headers_and_body(table, &own_rows);

    // One column of long prose is a layout wrapper.
    if headers.len() <= 1 && is_run_on_prose(&body_rows) {
        return Err(Rejection::RunOnProse);
    }

    // A row that exists only to hold a nested table; the nested table gets its own pass, so keeping
    // the wrapper would emit the same content twice — once flattened, once structured.
    if !body_rows.is_empty() && body_rows.iter().all(row_only_wraps_table) {
        return Err(Rejection::WrapsNestedTable);
    }
    let body_rows: Vec<_> = body_rows
        .into_iter()
        .filter(|row| !row_only_wraps_table(row))
        .collect();

    // A header-only shell around a real table.
    let all_empty = body_rows.is_empty()
        || body_rows.iter().all(|row| {
            direct_cells(row)
                .iter()
                .all(|cell| element_text(cell).is_empty())
        });
    if all_empty {
        return Err(Rejection::EmptyRows);
    }
    Ok(())
}

fn is_run_on_prose(rows: &[scraper::ElementRef<'_>]) -> bool {
    rows.iter().any(|row| {
        let cells = direct_cells(row);
        let text = cells
            .first()
            .map(|cell| {
                cell.text()
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        cells.len() <= 1 && text.chars().count() > RUN_ON_CELL_LEN
    })
}

/// This table's own `<tr>`s: a row whose **nearest** enclosing table is another one belongs to it.
fn own_rows<'a>(table: &scraper::ElementRef<'a>, css: &Css) -> Vec<scraper::ElementRef<'a>> {
    table
        .select(&css.row)
        .filter(|row| !belongs_to_nested_table(row, table))
        .collect()
}

/// Headers and body rows, in the three-branch order the captures pin.
fn headers_and_body<'a>(
    table: &scraper::ElementRef<'a>,
    own_rows: &[scraper::ElementRef<'a>],
) -> (Vec<String>, Vec<scraper::ElementRef<'a>>) {
    // 1. `thead th`, when the markup has them.
    let thead_th: Vec<String> = match parse("thead th") {
        Some(selector) => table
            .select(&selector)
            .filter(|cell| !belongs_to_nested_table(cell, table))
            .map(|cell| element_text(&cell))
            .collect(),
        None => Vec::new(),
    };
    if !thead_th.is_empty() {
        let in_thead = |row: &scraper::ElementRef<'_>| {
            // No `skip`: `ancestors()` starts at the parent, which is what has to contain the
            // `thead`.
            row.ancestors().any(|ancestor| match ancestor.value() {
                scraper::Node::Element(element) => element.name() == "thead",
                _ => false,
            })
        };
        let mut body: Vec<_> = own_rows
            .iter()
            .filter(|row| !in_thead(row))
            .cloned()
            .collect();
        if body.is_empty() {
            // A `thead` with no `tbody`: the header row is still the first row.
            body = own_rows.iter().skip(1).cloned().collect();
        }
        return (thead_th, body);
    }

    // 2. A first row of `th` cells.
    let Some(first) = own_rows.first() else {
        return (Vec::new(), Vec::new());
    };
    let ths: Vec<String> = direct_cells(first)
        .into_iter()
        .filter(|cell| cell.value().name() == "th")
        .map(|cell| element_text(&cell))
        .collect();
    if !ths.is_empty() {
        return (ths, own_rows.iter().skip(1).cloned().collect());
    }

    // 3. Synthesised names, so a headerless grid still produces keyed rows.
    let count = direct_cells(first).len();
    let headers = (1..=count).map(|index| format!("col_{index}")).collect();
    (headers, own_rows.to_vec())
}

/// True when `descendant` sits inside a table nested below `table`.
///
/// The **first** enclosing table decides. Scanning for "any table ancestor other than mine" would
/// classify a nested table's own rows as nested and drop the nested grid entirely.
fn belongs_to_nested_table(
    descendant: &scraper::ElementRef<'_>,
    table: &scraper::ElementRef<'_>,
) -> bool {
    for node in descendant.ancestors().skip(1) {
        if let scraper::Node::Element(element) = node.value()
            && element.name() == "table"
        {
            return node.id() != table.id();
        }
    }
    false
}

/// True when a row exists only to hold a nested table.
///
/// Text outside the nested table must be negligible, so a row that carries a caption alongside its
/// grid is still data.
fn row_only_wraps_table(row: &scraper::ElementRef<'_>) -> bool {
    let Some(table_selector) = parse("table") else {
        return false;
    };
    let cells = direct_cells(row);
    let wrapping: Vec<_> = cells
        .iter()
        .filter(|cell| cell.select(&table_selector).next().is_some())
        .collect();
    if wrapping.is_empty() {
        return false;
    }
    let normalise = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    for cell in wrapping {
        let mut inner = String::new();
        for nested in cell.select(&table_selector) {
            inner.push_str(&nested.text().collect::<String>());
        }
        let outside = normalise(&cell.text().collect::<String>()).chars().count() as i64
            - normalise(&inner).chars().count() as i64;
        if outside > RUN_ON_CELL_LEN as i64 {
            return false;
        }
    }
    true
}

/// Direct `td`/`th` children, never descending into a cell's nested table.
fn direct_cells<'a>(row: &scraper::ElementRef<'a>) -> Vec<scraper::ElementRef<'a>> {
    row.children()
        .filter_map(scraper::ElementRef::wrap)
        .filter(|child| matches!(child.value().name(), "td" | "th"))
        .collect()
}

// ---------------------------------------------------------------- site shapes

/// The site-specific record for this page, its title, and the name of the shape that read it.
///
/// A miss and a block are different answers, and the sentences say which: "no site extractor matched"
/// means the page is not one this build knows (the generic read is the fallback), while a block page
/// means the site refused — a caller that retries should not retry the same way.
pub fn site(html: &str, url: &str) -> Extracted {
    match crate::site::extract(html, url) {
        crate::site::Outcome::Hit(page) => {
            let mut data = serde_json::Map::new();
            data.insert(
                "extractor".into(),
                Value::String(page.extractor.to_string()),
            );
            data.insert("title".into(), Value::String(page.title));
            data.insert("record".into(), page.record);
            Extracted::Json(Value::Object(data))
        }
        crate::site::Outcome::Blocked { extractor, reason } => {
            Extracted::Nothing(format!("{reason} (site extractor: {extractor})"))
        }
        crate::site::Outcome::NoMatch => Extracted::Nothing(format!(
            "no site extractor matched this page; known sites: {}. Read it with the fetch tool for \
             its markdown, or use mode=structured",
            crate::site::NAMES.join(", ")
        )),
    }
}

// ---------------------------------------------------------------- entry point

/// Run one extraction against HTML this process already has.
pub fn run(request: &ExtractRequest, html: &str) -> (Extracted, Option<String>) {
    // `mode: schema` has two spellings: a known shape (`named_schema`) and a caller-supplied JSON
    // Schema. Only the first is implemented; the second is refused by name below.
    if request.mode == ExtractMode::Schema
        && let Some(name) = request.named_schema.as_deref()
    {
        return match crate::named_schema::run(name, html, &request.url) {
            Ok(Some(value)) => (Extracted::Json(value), None),
            Ok(None) => (
                Extracted::Nothing(format!("No {name} data found on page")),
                None,
            ),
            Err(message) => (Extracted::Nothing(message.clone()), Some(message)),
        };
    }
    if let Some(notice) = unimplemented_notice(request.mode) {
        return (
            Extracted::Nothing(notice.to_string()),
            Some(notice.to_string()),
        );
    }
    let extracted = match request.mode {
        ExtractMode::Metadata => Extracted::Metadata(metadata(html)),
        ExtractMode::Selector => match request.css_selector.as_deref() {
            Some(css) => selector(html, css, request.multiple),
            None => Extracted::Nothing("mode=selector needs a css_selector".to_string()),
        },
        ExtractMode::Tables => tables(html),
        ExtractMode::Structured => Extracted::Json(crate::extract_modes::structured(html)),
        ExtractMode::Brand => Extracted::Json(crate::extract_modes::brand(html, &request.url)),
        ExtractMode::Site => site(html, &request.url),
        _ => Extracted::Nothing("unsupported mode".to_string()),
    };
    (extracted, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"
    <html><head>
      <title>A page title</title>
      <meta name="description" content="A description">
      <meta name="author" content="A. Author">
      <meta property="article:published_time" content="2026-01-02T03:04:05">
      <meta name="keywords" content="rust, async , runtime">
      <meta property="og:image" content="https://e.com/og.png">
      <meta property="og:type" content="article">
      <link rel="canonical" href="https://e.com/canonical">
      <script type="application/ld+json">{"@type":"Article","headline":"H"}</script>
      <script type="application/ld+json">[{"@type":"A"},{"@type":"B"}]</script>
      <script type="application/ld+json">{"@graph":[{"@type":"C"}]}</script>
      <script type="application/ld+json">{broken json</script>
    </head><body>
      <table class="navbox"><tr><td>nav</td></tr></table>
      <table>
        <caption>Prices</caption>
        <thead><tr><th>Name</th><th>Price</th></tr></thead>
        <tbody><tr><td>apple</td><td>1</td></tr><tr><td>pear</td><td>2</td></tr></tbody>
      </table>
      <table><tr><th>Key</th><th>Value</th></tr><tr><td>k</td><td>v</td></tr></table>
      <table><tr><td>one</td><td>two</td></tr></table>
      <table><tr><td>a very long single cell that goes on and on and on and on and on and on and on and on and on and on and on and on and on and on</td></tr></table>
      <table><tr><td><table><tr><td>nested</td></tr></table></td></tr></table>
      <h1>Heading one</h1><h2>First</h2><h2>Second</h2>
    </body></html>
    "#;

    #[test]
    fn metadata_reads_every_field_and_its_fallbacks() {
        let metadata = metadata(PAGE);
        assert_eq!(metadata.title.as_deref(), Some("A page title"));
        assert_eq!(metadata.description.as_deref(), Some("A description"));
        assert_eq!(metadata.author.as_deref(), Some("A. Author"));
        assert_eq!(metadata.date.as_deref(), Some("2026-01-02T03:04:05"));
        assert_eq!(
            metadata.keywords.as_deref(),
            Some(
                [
                    "rust".to_string(),
                    "async".to_string(),
                    "runtime".to_string()
                ]
                .as_slice()
            )
        );
        assert_eq!(metadata.og_image.as_deref(), Some("https://e.com/og.png"));
        assert_eq!(metadata.og_type.as_deref(), Some("article"));
        assert_eq!(
            metadata.canonical_url.as_deref(),
            Some("https://e.com/canonical")
        );
    }

    #[test]
    fn a_page_with_only_twitter_tags_still_has_an_image() {
        // The fallback chain is the reason this test exists: a reader that knew only `og:image`
        // would report no image on a page that has one.
        let metadata = metadata(
            r#"<html><head><meta name="twitter:image" content="https://e.com/tw.png"></head></html>"#,
        );
        assert_eq!(metadata.og_image.as_deref(), Some("https://e.com/tw.png"));
        // And an absent field is absent, not present-and-null.
        assert_eq!(metadata.author, None);
    }

    #[test]
    fn an_empty_meta_content_is_not_a_value() {
        let metadata = metadata(
            r#"<html><head><meta name="author" content="  "><meta name="description" content="d"></head></html>"#,
        );
        assert_eq!(metadata.author, None);
    }

    #[test]
    fn jsonld_is_flattened_and_a_broken_block_is_skipped() {
        let doc = scraper::Html::parse_document(PAGE);
        let blocks = jsonld_blocks(&doc);
        // One object, two array elements, one `@graph` element; the broken block is dropped.
        assert_eq!(blocks.len(), 4, "{blocks:?}");
        assert_eq!(blocks[0]["@type"], "Article");
        assert_eq!(blocks[1]["@type"], "A");
        assert_eq!(blocks[2]["@type"], "B");
        assert_eq!(blocks[3]["@type"], "C");
    }

    #[test]
    fn a_page_without_jsonld_omits_the_key() {
        let metadata = metadata("<html><head><title>t</title></head></html>");
        assert_eq!(metadata.jsonld, None);
    }

    #[test]
    fn a_single_selector_answers_a_string_and_many_answer_an_array() {
        let one = selector(PAGE, "h1", false);
        let (data, error) = one.into_data();
        assert_eq!(error, None);
        assert_eq!(data, Value::String("Heading one".to_string()));

        let many = selector(PAGE, "h2", true);
        let (data, _) = many.into_data();
        assert_eq!(data, serde_json::json!(["First", "Second"]));

        // `multiple: false` keeps only the first of several matches.
        let first_only = selector(PAGE, "h2", false);
        let (data, _) = first_only.into_data();
        assert_eq!(data, Value::String("First".to_string()));
    }

    #[test]
    fn an_invalid_selector_is_reported_not_silently_empty() {
        let (data, error) = selector(PAGE, "h1[", true).into_data();
        assert_eq!(data, Value::Object(Map::new()));
        let message = error.expect("an error");
        assert!(message.contains("invalid CSS selector"), "{message}");
    }

    #[test]
    fn tables_skip_chrome_layout_and_wrapper_tables() {
        let Extracted::Tables(tables) = tables(PAGE) else {
            panic!("expected tables");
        };
        // The navbox, the run-on prose table and the wrapper-only table are gone.
        // The navbox (chrome), the long single-cell table (layout) and the wrapper table are gone;
        // the nested table inside the wrapper is still extracted, on its own pass.
        assert_eq!(tables.len(), 4, "{tables:#?}");

        assert_eq!(tables[0].caption.as_deref(), Some("Prices"));
        assert_eq!(tables[0].headers, vec!["Name", "Price"]);
        assert_eq!(tables[0].rows.len(), 2);
        assert_eq!(tables[0].rows[0]["Name"], "apple");

        // A first row of `th` becomes the header and leaves the body.
        assert_eq!(tables[1].headers, vec!["Key", "Value"]);
        assert_eq!(tables[1].rows.len(), 1);

        // A headerless grid gets synthesised names rather than nothing.
        assert_eq!(tables[2].headers, vec!["col_1", "col_2"]);
        assert_eq!(tables[2].rows[0]["col_1"], "one");

        // The nested grid, extracted once and on its own.
        assert_eq!(tables[3].rows[0]["col_1"], "nested");
    }

    #[test]
    fn a_nested_table_is_extracted_on_its_own_and_not_flattened_into_its_wrapper() {
        let html = r#"<table>
          <tr><td>outer</td></tr>
          <tr><td><table><tr><th>k</th></tr><tr><td>v</td></tr></table></td></tr>
        </table>"#;
        let Extracted::Tables(tables) = tables(html) else {
            panic!("expected tables");
        };
        // The wrapper row holds text ("outer" is a separate row), so the outer table survives with
        // one row; the nested grid is a table of its own with its own header.
        let nested = tables
            .iter()
            .find(|table| table.headers == vec!["k".to_string()])
            .expect("the nested table is extracted");
        assert_eq!(nested.rows[0]["k"], "v");
        assert!(
            !tables[0]
                .rows
                .iter()
                .any(|row| row.values().any(|v| v.as_str() == Some("v"))),
            "the outer table must not gain the nested cell"
        );
    }

    #[test]
    fn a_role_of_navigation_is_chrome_whatever_the_class_says() {
        let html = r#"<table role="navigation"><tr><th>a</th></tr><tr><td>b</td></tr></table>"#;
        let (data, error) = tables(html).into_data();
        assert_eq!(data, Value::Object(Map::new()));
        assert_eq!(error.as_deref(), Some("No tables found on page"));
    }

    #[test]
    fn a_page_with_no_tables_reports_the_message_and_an_empty_object() {
        let (data, error) = tables("<html><body><p>no grid here</p></body></html>").into_data();
        assert_eq!(
            data,
            Value::Object(Map::new()),
            "an empty object rather than null or an empty array"
        );
        assert_eq!(error.as_deref(), Some("No tables found on page"));
    }

    #[test]
    fn json_schema_extraction_is_still_refused_and_names_a_working_alternative() {
        let notice = unimplemented_notice(ExtractMode::Schema).expect("a notice");
        assert!(notice.contains("not implemented"), "{notice}");
        assert!(notice.contains("named_schema"), "{notice}");
        let request = ExtractRequest {
            url: "https://e.com".to_string(),
            mode: ExtractMode::Schema,
            ..Default::default()
        };
        let (extracted, also_notice) = run(&request, PAGE);
        assert_eq!(also_notice.as_deref(), Some(notice));
        let (data, error) = extracted.into_data();
        assert_eq!(data, Value::Object(Map::new()));
        assert_eq!(error.as_deref(), Some(notice));

        // The modes that used to share this refusal now run.
        for mode in [ExtractMode::Structured, ExtractMode::Brand] {
            assert!(unimplemented_notice(mode).is_none(), "{mode:?}");
        }
        assert!(unimplemented_notice(ExtractMode::Metadata).is_none());
    }

    #[test]
    fn a_table_budget_drops_trailing_rows_and_keeps_the_headers() {
        let table = serde_json::json!([{
            "headers": ["name", "value"],
            "rows": (0..50).map(|i| serde_json::json!({
                "name": format!("row {i}"),
                "value": "a value that costs tokens ".repeat(4),
            })).collect::<Vec<_>>()
        }]);
        let mut data = table.clone();
        let budget = 120;
        assert!(apply_budget(&mut data, budget));
        let rows = data[0]["rows"].as_array().unwrap();
        assert!(rows.len() < 50, "rows must be dropped: {}", rows.len());
        assert_eq!(data[0]["headers"], table[0]["headers"]);
    }

    #[test]
    fn a_selector_array_budget_drops_trailing_matches() {
        let mut data = serde_json::json!(
            (0..40)
                .map(|i| format!("match {i} with enough words to cost a few tokens"))
                .collect::<Vec<_>>()
        );
        assert!(apply_budget(&mut data, 40));
        assert!(data.as_array().unwrap().len() < 40);
    }

    #[test]
    fn a_string_budget_truncates_and_metadata_drops_jsonld() {
        let mut text = serde_json::to_value("word ".repeat(400)).unwrap();
        assert!(apply_budget(&mut text, 30));
        assert!(ferret_core::tokens::count_tokens(text.as_str().unwrap()) <= 30);

        let mut metadata = serde_json::json!({
            "title": "T",
            "jsonld": (0..20).map(|i| serde_json::json!({
                "@type": "Article",
                "headline": format!("block {i}"),
                "body": "text ".repeat(60),
            })).collect::<Vec<_>>(),
        });
        assert!(apply_budget(&mut metadata, 200));
        assert!(metadata["jsonld"].as_array().unwrap().len() < 20);
        assert_eq!(metadata["title"], "T");
    }

    #[test]
    fn data_under_the_budget_is_left_byte_for_byte_alone() {
        let original = serde_json::json!({"title": "T", "keywords": ["a", "b"]});
        let mut data = original.clone();
        assert!(!apply_budget(&mut data, 1000));
        assert_eq!(data, original);
    }

    #[test]
    fn the_envelope_carries_the_url_the_page_was_read_from() {
        let request = ExtractRequest::metadata("https://requested.example/");
        let output = output_for(
            &request,
            Extracted::Metadata(Metadata::default()),
            7,
            "https://redirected.example/final",
        );
        assert_eq!(
            output.source_url.as_deref(),
            Some("https://redirected.example/final")
        );
        assert_eq!(output.response_time_ms, Some(7));
    }
}
