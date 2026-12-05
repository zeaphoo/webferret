//! Literature indexes: arXiv, Semantic Scholar, OpenAlex, DBLP and OpenReview.
//!
//! Five sources for one vertical, because no single open index covers it: arXiv has the
//! preprints and nothing else, DBLP has the bibliographic record and no abstract, OpenAlex
//! has the citation graph, Semantic Scholar has the abstracts, OpenReview has the reviews.
//!
//! Every one of them reports a publication date, which is what makes `papers` the only
//! vertical where a date bound from the query changes the request rather than being
//! applied after the fact.

use std::time::Duration;

use serde_json::Value;

use super::json::{as_str, as_u64, strip_html, text_at, truncate, year_to_iso};
use crate::client::{ClientError, EngineClient};
use crate::engine::{Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult};

const SNIPPET_LIMIT: usize = 300;

macro_rules! json_engine {
    ($ty:ident, $name:literal) => {
        impl std::fmt::Debug for $ty {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(stringify!($ty))
            }
        }
    };
}

// ---------------------------------------------------------------- Semantic Scholar

pub struct SemanticScholarEngine {
    client: EngineClient,
    timeout: Duration,
}

impl SemanticScholarEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

json_engine!(SemanticScholarEngine, "semantic-scholar");

impl Engine for SemanticScholarEngine {
    fn name(&self) -> &'static str {
        "semantic-scholar"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let mut url = format!(
                "https://api.semanticscholar.org/graph/v1/paper/search?query={}&limit={}&fields=title,abstract,year,url,authors,externalIds,openAccessPdf",
                encode(&query.query),
                query.max_results
            );
            // The API's year form is `from-to`, with either side optional.
            let from_year = query.from_date.as_deref().and_then(year_of);
            let to_year = query.to_date.as_deref().and_then(year_of);
            if from_year.is_some() || to_year.is_some() {
                url.push_str(&format!(
                    "&year={}-{}",
                    from_year.map(|y| y.to_string()).unwrap_or_default(),
                    to_year.map(|y| y.to_string()).unwrap_or_default()
                ));
            }
            let body = get(&self.client, &url, self.timeout, "semantic-scholar").await?;
            Ok(parse_semantic_scholar(&body, query.max_results))
        })
    }
}

pub fn parse_semantic_scholar(body: &str, max: usize) -> Vec<RawResult> {
    let Ok(payload) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let papers = payload
        .get("data")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut out = Vec::new();
    for paper in papers.iter().take(max) {
        let Some(title) = as_str(paper.get("title").unwrap_or(&Value::Null)) else {
            continue;
        };
        // The open-access PDF is the paper itself; the record page is the fallback.
        let url = text_at(paper, &["openAccessPdf", "url"])
            .or_else(|| as_str(paper.get("url").unwrap_or(&Value::Null)));
        let Some(url) = url else { continue };
        let snippet = truncate(
            as_str(paper.get("abstract").unwrap_or(&Value::Null)).unwrap_or(""),
            SNIPPET_LIMIT,
        );
        let published_date = as_u64(paper.get("year").unwrap_or(&Value::Null)).map(year_to_iso);
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url: url.to_string(),
            snippet,
            published_date,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

// ------------------------------------------------------------------------- OpenAlex

pub struct OpenAlexEngine {
    client: EngineClient,
    timeout: Duration,
}

impl OpenAlexEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

json_engine!(OpenAlexEngine, "openalex");

impl Engine for OpenAlexEngine {
    fn name(&self) -> &'static str {
        "openalex"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            // No `mailto`: the polite pool wants a contact the operator actually reads,
            // and a placeholder address would speak for every install at once.
            let url = format!(
                "https://api.openalex.org/works?search={}&per_page={}",
                encode(&query.query),
                query.max_results
            );
            let body = get(&self.client, &url, self.timeout, "openalex").await?;
            Ok(parse_openalex(&body, query.max_results))
        })
    }
}

pub fn parse_openalex(body: &str, max: usize) -> Vec<RawResult> {
    let Ok(payload) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let works = payload
        .get("results")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut out = Vec::new();
    for work in works.iter().take(max) {
        let Some(title) = as_str(work.get("display_name").unwrap_or(&Value::Null)) else {
            continue;
        };
        // Prefer the DOI-resolved landing page; `id` is an OpenAlex URL that a reader
        // will find less useful than the publisher.
        let url = as_str(work.get("doi").unwrap_or(&Value::Null))
            .or_else(|| text_at(work, &["primary_location", "landing_page_url"]))
            .or_else(|| as_str(work.get("id").unwrap_or(&Value::Null)));
        let Some(url) = url else { continue };
        let abstract_text = work
            .get("abstract_inverted_index")
            .map(reconstruct_abstract)
            .unwrap_or_default();
        let published_date = as_str(work.get("publication_date").unwrap_or(&Value::Null))
            .map(str::to_string)
            .or_else(|| {
                as_u64(work.get("publication_year").unwrap_or(&Value::Null)).map(year_to_iso)
            });
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url: url.to_string(),
            snippet: truncate(&abstract_text, SNIPPET_LIMIT),
            published_date,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

/// OpenAlex stores an abstract as `{word: [positions]}`, so the text is the words in
/// position order. Getting this wrong yields a snippet that is plausible and wrong, which
/// is worse than an empty one.
fn reconstruct_abstract(inverted: &Value) -> String {
    let Some(map) = inverted.as_object() else {
        return String::new();
    };
    let mut positioned: Vec<(u64, &str)> = Vec::new();
    for (word, positions) in map {
        if let Some(list) = positions.as_array() {
            for position in list {
                if let Some(at) = position.as_u64() {
                    positioned.push((at, word.as_str()));
                }
            }
        }
    }
    positioned.sort_by_key(|(at, _)| *at);
    positioned
        .into_iter()
        .map(|(_, word)| word)
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------- DBLP

pub struct DblpEngine {
    client: EngineClient,
    timeout: Duration,
}

impl DblpEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

json_engine!(DblpEngine, "dblp");

impl Engine for DblpEngine {
    fn name(&self) -> &'static str {
        "dblp"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = format!(
                "https://dblp.org/search/publ/api?q={}&format=json&h={}",
                encode(&query.query),
                query.max_results
            );
            let body = get(&self.client, &url, self.timeout, "dblp").await?;
            Ok(parse_dblp(&body, query.max_results))
        })
    }
}

/// DBLP nests hits four levels deep, and returns a single object instead of an array when
/// there is exactly one hit. That second shape is the classic silent empty.
pub fn parse_dblp(body: &str, max: usize) -> Vec<RawResult> {
    let Ok(payload) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let hit = payload
        .get("result")
        .and_then(|r| r.get("hits"))
        .and_then(|h| h.get("hit"));
    let hits: Vec<&Value> = match hit {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Object(_)) => vec![hit.unwrap()],
        _ => Vec::new(),
    };

    let mut out = Vec::new();
    for entry in hits.into_iter().take(max) {
        let info = entry.get("info").unwrap_or(&Value::Null);
        let Some(title) = as_str(info.get("title").unwrap_or(&Value::Null)) else {
            continue;
        };
        // `ee` is the paper at the publisher; `url` is the DBLP record. Prefer the paper.
        let url = as_str(info.get("ee").unwrap_or(&Value::Null))
            .or_else(|| as_str(info.get("url").unwrap_or(&Value::Null)));
        let Some(url) = url else { continue };

        // DBLP has no abstracts, so the snippet is assembled from the fields it does
        // return: authors first (the most common way a paper is searched), then venue and
        // year.
        let authors = author_names(info.get("authors").unwrap_or(&Value::Null));
        let venue = as_str(info.get("venue").unwrap_or(&Value::Null)).unwrap_or("");
        let year = as_str(info.get("year").unwrap_or(&Value::Null)).unwrap_or("");
        let venue_year = [venue, year]
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        let snippet = [authors.as_str(), venue_year.as_str()]
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" — ");
        let published_date = year
            .parse::<u64>()
            .ok()
            .filter(|_| year.len() == 4)
            .map(year_to_iso);

        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url: url.to_string(),
            snippet: truncate(&snippet, SNIPPET_LIMIT),
            published_date,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

fn author_names(authors: &Value) -> String {
    let list = authors
        .get("author")
        .map(|a| match a {
            Value::Array(items) => items.iter().collect::<Vec<_>>(),
            other => vec![other],
        })
        .unwrap_or_default();
    list.iter()
        .filter_map(|a| match a {
            Value::Object(_) => as_str(a.get("text").unwrap_or(&Value::Null)).map(str::to_string),
            other => as_str(other).map(str::to_string),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

// ---------------------------------------------------------------------- OpenReview

pub struct OpenReviewEngine {
    client: EngineClient,
    timeout: Duration,
}

impl OpenReviewEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

json_engine!(OpenReviewEngine, "openreview");

impl Engine for OpenReviewEngine {
    fn name(&self) -> &'static str {
        "openreview"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = format!(
                "https://api2.openreview.net/notes/search?term={}&limit={}",
                encode(&query.query),
                query.max_results
            );
            let body = get(&self.client, &url, self.timeout, "openreview").await?;
            Ok(parse_openreview(&body, query.max_results))
        })
    }
}

pub fn parse_openreview(body: &str, max: usize) -> Vec<RawResult> {
    let Ok(payload) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let notes = payload
        .get("notes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut out = Vec::new();
    for note in notes.iter().take(max) {
        // Content values are wrapped: `{"title": {"value": "..."}}`.
        let Some(title) = text_at(note, &["content", "title", "value"]) else {
            continue;
        };
        let Some(forum) = as_str(note.get("forum").unwrap_or(&Value::Null)) else {
            continue;
        };
        let snippet = truncate(
            text_at(note, &["content", "abstract", "value"]).unwrap_or(""),
            SNIPPET_LIMIT,
        );
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.to_string(),
            url: format!("https://openreview.net/forum?id={forum}"),
            snippet,
            published_date: None,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

// --------------------------------------------------------------------------- arXiv

/// arXiv answers with Atom XML, not JSON, and its `id` is the paper's own URL.
pub struct ArxivEngine {
    client: EngineClient,
    timeout: Duration,
}

impl ArxivEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }
}

json_engine!(ArxivEngine, "arxiv");

impl Engine for ArxivEngine {
    fn name(&self) -> &'static str {
        "arxiv"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move { self.client.prepare().await })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = format!(
                "http://export.arxiv.org/api/query?search_query=all:{}&max_results={}&sortBy=relevance",
                encode(&query.query),
                query.max_results
            );
            let body = get(&self.client, &url, self.timeout, "arxiv").await?;
            let mut results = parse_arxiv(&body, query.max_results);
            // arXiv has a date-range parameter of its own, but it is expressed in its
            // query language and silently ignored when malformed. Filtering the mapped
            // results is the version that cannot fail quietly.
            if query.from_date.is_some() || query.to_date.is_some() {
                results.retain(|r| {
                    let Some(date) = r.published_date.as_deref() else {
                        return false;
                    };
                    let day = |s: &str| s.split('T').next().unwrap_or(s).to_string();
                    query
                        .from_date
                        .as_deref()
                        .is_none_or(|f| day(date) >= day(f))
                        && query.to_date.as_deref().is_none_or(|t| day(date) <= day(t))
                });
            }
            Ok(results)
        })
    }
}

pub fn parse_arxiv(xml: &str, max: usize) -> Vec<RawResult> {
    let doc = scraper::Html::parse_document(xml);
    let Ok(entry_sel) = scraper::Selector::parse("entry") else {
        return Vec::new();
    };
    let field = |sel: &str| scraper::Selector::parse(sel).ok();
    let id_sel = field("id");
    let title_sel = field("title");
    let summary_sel = field("summary");
    let published_sel = field("published");

    let text = |node: &scraper::ElementRef<'_>, sel: &Option<scraper::Selector>| {
        sel.as_ref()
            .and_then(|s| node.select(s).next())
            .map(|e| e.text().collect::<String>().trim().to_string())
    };

    let mut out = Vec::new();
    for entry in doc.select(&entry_sel).take(max) {
        let Some(id) = text(&entry, &id_sel) else {
            continue;
        };
        let Some(title) = text(&entry, &title_sel) else {
            continue;
        };
        let summary = text(&entry, &summary_sel).unwrap_or_default();
        let published_date = text(&entry, &published_sel)
            .and_then(|p| p.split('T').next().map(|d| format!("{d}T00:00:00.000Z")));
        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title: title.split_whitespace().collect::<Vec<_>>().join(" "),
            url: id,
            snippet: truncate(&strip_html(&summary), SNIPPET_LIMIT),
            published_date,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

// --------------------------------------------------------------------------- shared

async fn get(
    client: &EngineClient,
    url: &str,
    timeout: Duration,
    engine: &'static str,
) -> Result<String, EngineFailure> {
    match client.get(url, &[("Accept", "application/json")]).await {
        Ok(response) => {
            if response.status == 429 {
                return Err(EngineFailure::RateLimit {
                    detail: format!("{engine} returned 429"),
                    retry_after_ms: response
                        .header("retry-after")
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(|s| s * 1000),
                });
            }
            if !(200..300).contains(&response.status) {
                return Err(EngineFailure::Error(format!(
                    "{engine} returned HTTP {}",
                    response.status
                )));
            }
            Ok(response.body)
        }
        Err(ClientError::Timeout) => Err(EngineFailure::Timeout(format!(
            "{engine} did not answer within {}ms",
            timeout.as_millis()
        ))),
        Err(ClientError::Transport(message)) => {
            Err(EngineFailure::Error(format!("{engine}: {message}")))
        }
    }
}

fn year_of(date: &str) -> Option<i64> {
    date.split('-').next()?.parse().ok()
}

fn encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_scholar_prefers_the_open_access_pdf() {
        let body = r#"{"data":[{"title":"A paper","abstract":"An abstract","year":2024,
            "url":"https://www.semanticscholar.org/paper/x",
            "openAccessPdf":{"url":"https://example.com/paper.pdf"}}]}"#;
        let results = parse_semantic_scholar(body, 10);
        assert_eq!(results[0].url, "https://example.com/paper.pdf");
        assert_eq!(
            results[0].published_date.as_deref(),
            Some("2024-01-01T00:00:00.000Z")
        );
    }

    #[test]
    fn semantic_scholar_falls_back_to_the_record_page() {
        let body =
            r#"{"data":[{"title":"A paper","url":"https://www.semanticscholar.org/paper/x"}]}"#;
        assert_eq!(
            parse_semantic_scholar(body, 10)[0].url,
            "https://www.semanticscholar.org/paper/x"
        );
    }

    #[test]
    fn openalex_reconstructs_an_abstract_from_its_inverted_index() {
        let body = r#"{"results":[{"display_name":"Title","doi":"https://doi.org/10.1/x",
            "abstract_inverted_index":{"world": [1], "hello": [0]}}]}"#;
        let results = parse_openalex(body, 10);
        assert_eq!(results[0].snippet, "hello world");
        assert_eq!(results[0].url, "https://doi.org/10.1/x");
    }

    #[test]
    fn dblp_reads_the_deeply_nested_shape() {
        let body = r#"{"result":{"hits":{"hit":[
            {"info":{"title":"Deep learning","ee":"https://doi.org/10.1/y","venue":"NeurIPS","year":"2021",
             "authors":{"author":[{"text":"A. Author"},{"text":"B. Author"}]}}}]}}}"#;
        let results = parse_dblp(body, 10);
        assert_eq!(results[0].title, "Deep learning");
        assert_eq!(results[0].url, "https://doi.org/10.1/y");
        assert_eq!(results[0].snippet, "A. Author, B. Author — NeurIPS 2021");
        assert_eq!(
            results[0].published_date.as_deref(),
            Some("2021-01-01T00:00:00.000Z")
        );
    }

    /// The shape that silently produces nothing if it is missed.
    #[test]
    fn dblp_handles_a_single_hit_object() {
        let body = r#"{"result":{"hits":{"hit":{"info":{"title":"One","url":"https://dblp.org/x","year":"2020"}}}}}"#;
        let results = parse_dblp(body, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "One");
    }

    #[test]
    fn a_dblp_payload_with_no_hits_key_is_empty() {
        let body = r#"{"result":{"hits":{}}}"#;
        assert!(parse_dblp(body, 10).is_empty());
    }

    #[test]
    fn openreview_unwraps_the_value_objects() {
        let body = r#"{"notes":[{"forum":"abc","content":{"title":{"value":"Reviewed paper"},
            "abstract":{"value":"Its abstract"}}}]}"#;
        let results = parse_openreview(body, 10);
        assert_eq!(results[0].title, "Reviewed paper");
        assert_eq!(results[0].url, "https://openreview.net/forum?id=abc");
        assert_eq!(results[0].snippet, "Its abstract");
    }

    #[test]
    fn arxiv_reads_atom_xml() {
        let xml = r#"<?xml version="1.0"?><feed xmlns="http://www.w3.org/2005/Atom">
            <entry>
              <id>http://arxiv.org/abs/2401.00001v1</id>
              <title>Attention   is all you need</title>
              <summary>  An abstract with
              a newline.  </summary>
              <published>2024-01-02T18:00:00Z</published>
            </entry></feed>"#;
        let results = parse_arxiv(xml, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Attention is all you need");
        assert_eq!(results[0].url, "http://arxiv.org/abs/2401.00001v1");
        assert_eq!(results[0].snippet, "An abstract with a newline.");
        assert_eq!(
            results[0].published_date.as_deref(),
            Some("2024-01-02T00:00:00.000Z")
        );
    }

    #[test]
    fn malformed_payloads_are_empty_not_fatal() {
        assert!(parse_semantic_scholar("<html>", 10).is_empty());
        assert!(parse_openalex("not json", 10).is_empty());
        assert!(parse_dblp("", 10).is_empty());
        assert!(parse_openreview("{}", 10).is_empty());
        assert!(parse_arxiv("<html></html>", 10).is_empty());
    }
}
