//! The `extract` tool: structured data out of a page, by mode.
//!
//! Three modes are implemented and they are the three the capture proves:
//! `metadata` (11 fields plus JSON-LD), `selector` (CSS, single or many) and `tables`
//! (grid extraction with the reference's chrome and layout-table defences). The other
//! three — `schema`, `structured`, `brand` — are recognised and reported as unimplemented
//! rather than quietly returning the wrong shape, because a `schema` call that answers
//! with metadata is worse than one that says it cannot.
//!
//! # Why the shape is `serde_json::Value`
//!
//! `data` is a union of five shapes chosen by the sibling `mode`: a string, an array of
//! strings, an array of tables, a metadata object, a structured object. There is no
//! discriminator inside it, so a Rust enum would have to guess from presence and a struct
//! would be wrong for four of the five. The typed constructors live here
//! ([`Metadata`], [`Table`]) and are serialised into it.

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
/// Every field is optional because every field is genuinely absent on some pages — the
/// capture's 8 runs prove it: `title` appears in 60%, `date` in 20%.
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

/// One extracted grid. `rows` are keyed by header name, which is why they are maps
/// rather than structs: a page decides its own column names.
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
    /// The extraction found nothing to return, with the message the reference uses.
    Nothing(String),
}

impl Extracted {
    /// The `data` value and the optional `error` the reference pairs with it.
    pub fn into_data(self) -> (Value, Option<String>) {
        match self {
            Self::Metadata(m) => (serde_json::to_value(m).unwrap_or(Value::Null), None),
            Self::Selector(items) => (
                if items.len() == 1 && !items.is_empty() {
                    // A single-element selector answers a string, not an array — the
                    // capture's x07 proves it, and the two modes share one field.
                    Value::String(items.into_iter().next().unwrap_or_default())
                } else {
                    serde_json::to_value(items).unwrap_or(Value::Array(Vec::new()))
                },
                None,
            ),
            Self::Tables(tables) => (serde_json::to_value(tables).unwrap_or(Value::Null), None),
            Self::Nothing(message) => (Value::Object(Map::new()), Some(message)),
        }
    }
}

/// Build the wire payload from an extraction.
///
/// `source_url` is what the caller asked for; use [`output_for`] with the URL the page
/// came from when a redirect may have moved it.
pub fn output(request: &ExtractRequest, extracted: Extracted, elapsed_ms: u64) -> ExtractOutput {
    output_for(request, extracted, elapsed_ms, &request.url)
}

/// The same, with the URL the page was actually read from.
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
    }
}

/// The unimplemented modes, named so a caller learns which one they asked for.
pub fn unimplemented_notice(mode: ExtractMode) -> Option<&'static str> {
    match mode {
        ExtractMode::Schema => Some(
            "mode=schema is not implemented in this build; it needs the JSON-Schema \
             extractor. Use mode=metadata, mode=tables or mode=selector.",
        ),
        ExtractMode::Structured => Some(
            "mode=structured is not implemented in this build; it needs the definition, \
             key-value and chart-hint extractors. Use mode=metadata, mode=tables or \
             mode=selector.",
        ),
        ExtractMode::Brand => Some(
            "mode=brand is not implemented in this build; it needs the brand palette and \
             provenance extractors. Use mode=metadata, mode=tables or mode=selector.",
        ),
        _ => None,
    }
}

// ------------------------------------------------------------------------- metadata

/// Read the metadata a page advertises.
///
/// The fallback chains are the reference's and they are not cosmetic: `og:image` is the
/// primary but some sites ship only `twitter:image` or `og:image:secure_url`, and the
/// difference is a caller seeing an image or nothing.
pub fn metadata(html: &str) -> Metadata {
    let doc = scraper::Html::parse_document(html);
    let mut out = Metadata::default();

    if let Some(title) = text_of(&doc, "title") {
        out.title = Some(title);
    }
    out.description = first_present(&[
        meta_content(&doc, "description"),
        meta_content(&doc, "og:description"),
        meta_content(&doc, "twitter:description"),
    ]);
    out.author = meta_content(&doc, "author");
    out.date = first_present(&[
        meta_content(&doc, "date"),
        meta_content(&doc, "article:published_time"),
    ]);
    out.keywords = meta_content(&doc, "keywords").map(|raw| {
        raw.split(',')
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_string)
            .collect()
    });
    out.og_image = first_present(&[
        meta_content(&doc, "og:image"),
        meta_content(&doc, "og:image:secure_url"),
        meta_content(&doc, "twitter:image"),
        meta_content(&doc, "twitter:image:src"),
    ]);
    out.og_type = first_present(&[
        meta_content(&doc, "og:type"),
        meta_content(&doc, "twitter:card"),
    ]);
    out.canonical_url = select_attr(&doc, "link[rel=\"canonical\"]", "href");

    let jsonld = jsonld_blocks(&doc);
    if !jsonld.is_empty() {
        out.jsonld = Some(jsonld);
    }
    out
}

/// JSON-LD blocks, flattened out of arrays and `@graph` wrappers.
///
/// A malformed block is skipped rather than failing the whole extraction: pages in the
/// wild carry broken JSON-LD, and losing the other blocks because of one would be worse.
pub fn jsonld_blocks(doc: &scraper::Html) -> Vec<Value> {
    let Ok(selector) = scraper::Selector::parse("script[type=\"application/ld+json\"]") else {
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

// ------------------------------------------------------------------------- selector

/// CSS selection: one element's text, or every matching element's.
pub fn selector(html: &str, css: &str, multiple: bool) -> Extracted {
    let doc = scraper::Html::parse_document(html);
    let Ok(selector) = scraper::Selector::parse(css) else {
        return Extracted::Nothing(format!("invalid CSS selector: {css}"));
    };
    let texts: Vec<String> = doc
        .select(&selector)
        .map(|el| el.text().collect::<String>().trim().to_string())
        .collect();

    if multiple {
        return Extracted::Selector(texts);
    }
    Extracted::Selector(texts.into_iter().take(1).collect())
}

// --------------------------------------------------------------------------- tables

/// Table chrome: navigation and metadata boxes that are not data.
///
/// The reference measures this: extracting tables on Wikipedia returned the navbox cells
/// ("Cite this page | Wikidata item") instead of the article's real tables.
const CHROME_CLASS_TOKENS: &[&str] = &[
    "navbox",
    "infobox",
    "infobox-data-row-only",
    "sidebar",
    "metadata",
    "sistersitebox",
    "mw-collapsible",
];

/// A single-column cell longer than this is prose in a layout table, not data.
const RUN_ON_CELL_LEN: usize = 120;

pub fn tables(html: &str) -> Extracted {
    let doc = scraper::Html::parse_document(html);
    let Ok(table_selector) = scraper::Selector::parse("table") else {
        return Extracted::Nothing("No tables found on page".to_string());
    };

    let all: Vec<_> = doc.select(&table_selector).collect();
    let mut out = Vec::new();
    for table in all.iter().filter(|t| !is_chrome(t)) {
        if let Some(extracted) = table_of(table) {
            out.push(extracted);
        }
    }
    if out.is_empty() {
        return Extracted::Nothing("No tables found on page".to_string());
    }
    Extracted::Tables(out)
}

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

fn table_of(table: &scraper::ElementRef<'_>) -> Option<Table> {
    let caption = select_text(table, "caption").filter(|c| !c.is_empty());

    // Headers come from `thead th`, then a first row of `th`, then synthesised names. The
    // third branch is what produces the capture's `col_1, col_2, col_3`.
    let thead_th = cells_matching(table, "thead th");
    // Only THIS table's rows: `select` descends through nested tables, which would lend
    // a nested grid's rows to its parent and emit the same data twice.
    let own_rows: Vec<_> = table
        .select(&compile("tr")?)
        .filter(|row| !belongs_to_nested_table(row, table))
        .collect();

    let (headers, body_rows): (Vec<String>, Vec<_>) = if !thead_th.is_empty() {
        let in_thead = |row: &scraper::ElementRef<'_>| {
            // No `skip`: a `<tr>`'s own ancestors chain is what has to contain the
            // `thead`, and `ancestors()` on an element starts at its parent.
            row.ancestors().any(|a| match a.value() {
                scraper::Node::Element(el) => el.name() == "thead",
                _ => false,
            })
        };
        let mut body: Vec<_> = own_rows
            .iter()
            .filter(|row| !in_thead(row))
            .cloned()
            .collect();
        if body.is_empty() {
            body = own_rows.iter().skip(1).cloned().collect();
        }
        (thead_th, body)
    } else {
        let first = own_rows.first()?;
        let ths: Vec<String> = direct_cells(first)
            .into_iter()
            .filter(|c| c.value().name() == "th")
            .map(|c| c.text().collect::<String>().trim().to_string())
            .collect();
        if ths.is_empty() {
            let count = direct_cells(first).len();
            let headers = (1..=count).map(|i| format!("col_{i}")).collect();
            (headers, own_rows.clone())
        } else {
            (ths, own_rows.iter().skip(1).cloned().collect())
        }
    };

    // A single-column table of long run-on cells is a layout wrapper. The reference
    // salvages it as list rows; this port skips it, because the salvage heuristics (rank
    // ordinals, interleaved listings, sparse grids) are a separate body of work and a
    // half-port of them would produce tables that look structured and are not.
    if headers.len() <= 1 {
        let run_on = body_rows.iter().any(|row| {
            let cells = direct_cells(row);
            let text = cells
                .first()
                .map(|c| c.text().collect::<String>())
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            cells.len() <= 1 && text.chars().count() > RUN_ON_CELL_LEN
        });
        if run_on {
            return None;
        }
    }

    // A row whose only meaningful content is a nested table is a layout wrapper: the
    // nested table is extracted on its own pass, so keeping the wrapper would emit the
    // same content twice — once flattened, once structured.
    let body_rows: Vec<_> = body_rows
        .into_iter()
        .filter(|row| !row_only_wraps_table(row))
        .collect();

    let mut rows = Vec::new();
    for row in &body_rows {
        let cells = direct_cells(row);
        let mut obj = Map::new();
        for (i, header) in headers.iter().enumerate() {
            let text = cells
                .get(i)
                .map(|c| c.text().collect::<String>().trim().to_string())
                .unwrap_or_default();
            obj.insert(header.clone(), Value::String(text));
        }
        rows.push(obj);
    }

    // A parent layout table wrapping a nested data table produces a header-only table
    // whose cells are all empty; the nested table is extracted on its own pass.
    if rows.is_empty()
        || rows
            .iter()
            .all(|r| r.values().all(|v| v.as_str().is_none_or(str::is_empty)))
    {
        return None;
    }

    Some(Table {
        caption,
        headers,
        rows,
    })
}

/// True when `descendant` sits inside a table nested below `table`.
fn belongs_to_nested_table(
    descendant: &scraper::ElementRef<'_>,
    table: &scraper::ElementRef<'_>,
) -> bool {
    // The FIRST enclosing table decides: if it is not `table` itself, this descendant
    // belongs to a nested one. Scanning for "any table ancestor other than table" would
    // classify a nested table's own rows as nested, and drop the nested grid entirely.
    for node in descendant.ancestors().skip(1) {
        if let scraper::Node::Element(el) = node.value()
            && el.name() == "table"
        {
            return node.id() != table.id();
        }
    }
    false
}

/// True when a row exists only to hold a nested table.
///
/// Text outside the nested table must be negligible, so a row that carries a caption
/// alongside its nested grid is still data.
fn row_only_wraps_table(row: &scraper::ElementRef<'_>) -> bool {
    let cells = direct_cells(row);
    if cells.is_empty() {
        return false;
    }
    let wrapping: Vec<_> = cells
        .iter()
        .filter(|c| compile("table").is_some_and(|t| c.select(&t).next().is_some()))
        .collect();
    if wrapping.is_empty() {
        return false;
    }
    for cell in wrapping {
        let mut inner = String::new();
        if let Some(sel) = compile("table") {
            for t in cell.select(&sel) {
                inner.push_str(&t.text().collect::<String>());
            }
        }
        let cell_text = cell.text().collect::<String>();
        let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let outside = norm(&cell_text).chars().count() as i64 - norm(&inner).chars().count() as i64;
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
        .filter(|c| matches!(c.value().name(), "td" | "th"))
        .collect()
}

fn cells_matching(table: &scraper::ElementRef<'_>, pattern: &str) -> Vec<String> {
    match scraper::Selector::parse(pattern) {
        Ok(selector) => table
            .select(&selector)
            .filter(|c| !belongs_to_nested_table(c, table))
            .map(|c| c.text().collect::<String>().trim().to_string())
            .collect(),
        Err(_) => Vec::new(),
    }
}

// --------------------------------------------------------------------------- helpers

fn compile(pattern: &str) -> Option<scraper::Selector> {
    scraper::Selector::parse(pattern).ok()
}

fn text_of(doc: &scraper::Html, css: &str) -> Option<String> {
    let selector = compile(css)?;
    doc.select(&selector)
        .next()
        .map(|el| el.text().collect::<String>().trim().to_string())
        .filter(|t| !t.is_empty())
}

fn select_text(node: &scraper::ElementRef<'_>, css: &str) -> Option<String> {
    let selector = compile(css)?;
    node.select(&selector)
        .next()
        .map(|el| el.text().collect::<String>().trim().to_string())
}

fn select_attr(doc: &scraper::Html, css: &str, attr: &str) -> Option<String> {
    let selector = compile(css)?;
    doc.select(&selector)
        .next()
        .and_then(|el| el.value().attr(attr))
        .map(str::to_string)
        .filter(|v| !v.is_empty())
}

fn meta_content(doc: &scraper::Html, name: &str) -> Option<String> {
    let selector = compile(&format!("meta[name=\"{name}\"], meta[property=\"{name}\"]"))?;
    doc.select(&selector)
        .next()
        .and_then(|el| el.value().attr("content"))
        .map(str::to_string)
        .filter(|v| !v.is_empty())
}

fn first_present(candidates: &[Option<String>]) -> Option<String> {
    candidates.iter().flatten().next().cloned()
}

/// Run one extraction against HTML this process already has.
///
/// `mode` decides which extractor runs; the three unimplemented modes answer with a
/// notice and no data rather than a plausible-looking wrong shape.
pub fn run(request: &ExtractRequest, html: &str) -> (Extracted, Option<String>) {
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
    fn metadata_reads_every_field_the_reference_reads() {
        let m = metadata(PAGE);
        assert_eq!(m.title.as_deref(), Some("A page title"));
        assert_eq!(m.description.as_deref(), Some("A description"));
        assert_eq!(m.author.as_deref(), Some("A. Author"));
        assert_eq!(m.date.as_deref(), Some("2026-01-02T03:04:05"));
        assert_eq!(
            m.keywords.as_deref(),
            Some(
                &[
                    "rust".to_string(),
                    "async".to_string(),
                    "runtime".to_string()
                ][..]
            )
        );
        assert_eq!(m.og_image.as_deref(), Some("https://e.com/og.png"));
        assert_eq!(m.og_type.as_deref(), Some("article"));
        assert_eq!(m.canonical_url.as_deref(), Some("https://e.com/canonical"));
    }

    #[test]
    fn jsonld_is_flattened_and_a_broken_block_is_skipped() {
        let m = metadata(PAGE);
        let blocks = m.jsonld.expect("json-ld is present");
        assert_eq!(
            blocks.len(),
            4,
            "one object, two array members, one @graph member"
        );
        let types: Vec<&str> = blocks
            .iter()
            .filter_map(|b| b.get("@type").and_then(Value::as_str))
            .collect();
        assert_eq!(types, vec!["Article", "A", "B", "C"]);
    }

    #[test]
    fn a_single_selector_answers_a_string_and_many_answer_an_array() {
        match selector(PAGE, "h1", false) {
            Extracted::Selector(items) => assert_eq!(items, vec!["Heading one"]),
            other => panic!("{other:?}"),
        }
        match selector(PAGE, "h2", true) {
            Extracted::Selector(items) => assert_eq!(items, vec!["First", "Second"]),
            other => panic!("{other:?}"),
        }
        // ...and the wire shape follows: one match is a string, several are an array.
        let (one, _) = selector(PAGE, "h1", false).into_data();
        assert!(one.is_string());
        let (many, _) = selector(PAGE, "h2", true).into_data();
        assert!(many.is_array());
    }

    #[test]
    fn an_invalid_selector_is_reported_not_silently_empty() {
        match selector(PAGE, "h1[[", false) {
            Extracted::Nothing(message) => assert!(message.contains("invalid CSS selector")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn tables_skip_chrome_layout_and_wrapper_tables() {
        match tables(PAGE) {
            Extracted::Tables(tables) => {
                // navbox (chrome), the long single-cell table (layout) and the wrapper
                // row (only holds the nested table) are gone; the nested table itself is
                // extracted once, on its own pass.
                assert_eq!(
                    tables.len(),
                    4,
                    "chrome, layout and wrapper tables are gone"
                );
                assert_eq!(tables[0].caption.as_deref(), Some("Prices"));
                assert_eq!(tables[0].headers, vec!["Name", "Price"]);
                assert_eq!(
                    tables[0].rows[1].get("Name").and_then(Value::as_str),
                    Some("pear")
                );
                // A `<th>` first row is a header row, not data.
                assert_eq!(tables[1].headers, vec!["Key", "Value"]);
                // Neither is a header row, so the columns are synthesised.
                assert_eq!(tables[2].headers, vec!["col_1", "col_2"]);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_page_with_no_tables_reports_the_reference_message() {
        match tables("<html><body><p>nothing</p></body></html>") {
            Extracted::Nothing(message) => assert_eq!(message, "No tables found on page"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_unimplemented_modes_say_which_one_they_are() {
        for mode in [
            ExtractMode::Schema,
            ExtractMode::Structured,
            ExtractMode::Brand,
        ] {
            let notice = unimplemented_notice(mode).expect("every unimplemented mode names itself");
            assert!(notice.contains(into_name(mode)), "{notice}");
            assert!(
                notice.contains("mode=metadata"),
                "the notice names what does work"
            );
        }
        assert!(unimplemented_notice(ExtractMode::Metadata).is_none());
    }

    fn into_name(mode: ExtractMode) -> &'static str {
        match mode {
            ExtractMode::Schema => "schema",
            ExtractMode::Structured => "structured",
            ExtractMode::Brand => "brand",
            _ => "",
        }
    }
}
