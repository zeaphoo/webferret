//! The two documents a client discovers the API with: `/v1/tools` and `/openapi.json`.
//!
//! Behaviour is specified in `docs/spec/serve-openapi.md`. The rule that matters, and the reason this
//! module is not a hand-written document: **nothing here restates a fact the server already
//! knows.**
//!
//! * The path set comes from [`crate::router::TOOLS`] — the same list the router dispatches on.
//! * A request body's schema comes from `schemars`'s view of the same parameter type the MCP surface
//!   registers, with the bounds from [`crate::limits::CLAMP_TABLE`] — the table the router enforces.
//! * A success payload's schema comes from the generated wire type the handler serialises, so a
//!   field the handler can emit is a field the document names.
//!
//! A hand-maintained document is a second description of the API, and it is wrong the day someone
//! adds a field. This one cannot be.
//!
//! # Where the document necessarily differs from another implementation's
//!
//! `info.title`, `info.version` and `info.description` describe *this* product; the tool list is this
//! build's (two tools fewer than the reference). The path shape, the method, the optional-security
//! pair, the error-envelope schema and the twelve error statuses are kept identical, because a client
//! parses those and has no reason to care whose server answered.

use serde_json::{Map, Value, json};

use crate::limits::CLAMP_TABLE;
use crate::router::TOOLS;

/// The one-line summary and the longer description of each tool, in one table.
///
/// One table rather than two `match`es: a tool added to [`TOOLS`] without a row here would otherwise
/// be served with a placeholder description, and nothing would say so. A test asserts every tool has
/// a row.
const TOOL_DOCS: &[(&str, &str, &str)] = &[
    (
        "search",
        "Search the web across public engines.",
        "Multi-engine search with weighted rank fusion, a per-result score decomposition, \
         domain/date/exact-phrase narrows, and an optional page-reading pass (`read`, `deep`, \
         `include_full_markdown`) that returns verbatim evidence with source spans and citations. \
         The default `balanced` tier does not read pages and reports `fetch_time_ms: 0`. A \
         response whose `status` is `failed` is a 502 that still carries `results`, `reason` and \
         `engine_telemetry`: the failure and its explanation arrive together.",
    ),
    (
        "fetch",
        "Fetch one URL as clean markdown.",
        "Fetches one URL through the ladder — cache, then plain HTTP — and reports which rung \
         served the bytes. `section` returns one heading's subtree, `max_content_chars` cuts at a \
         boundary, `mode=cache` serves only the stored copy, and a PDF is returned as its text. A \
         `browser_unavailable` failure means this host cannot render, which is a fact about the \
         host and not about the page.",
    ),
    (
        "crawl",
        "Crawl one origin, robots-aware.",
        "Breadth-first, depth-first, sitemap-seeded or URL-only map from a seed. Same-origin only, \
         `robots.txt` respected, requests paced per origin and revalidated with ETags, bounded by \
         depth and page count. Every visited page lands in the cache.",
    ),
    (
        "cache",
        "The local cache as a surface.",
        "Full-text search over stored pages, counts and byte size, a filtered clear, and a change \
         check that re-fetches each matching page and reports what moved. Reads never touch the \
         network; `check_changes` does.",
    ),
    (
        "extract",
        "Structured extraction from one URL.",
        "`metadata`, `selector`, `tables`, `structured` and `brand` are implemented, as is \
         `schema` with a `named_schema` (Article, Recipe, Product, CodeSnippet, Paper, \
         EventListing, JobPosting). `schema` with a caller-supplied JSON Schema is not, and says \
         so in `notice` rather than returning a different shape under the requested name.",
    ),
    (
        "find_similar",
        "Find pages similar to a URL or a concept.",
        "Full-text over the local cache and a web search, fused by reciprocal rank, plus a vector \
         leg when an embedding service is configured and `ferret embed` has filled the local table. \
         `embedding_available` says whether that third leg can answer, so a keyword-only result is \
         never presented as a semantic one.",
    ),
    (
        "diff",
        "Compare two texts and report what changed.",
        "A unified diff, hunks, or a summary. Runs offline: a pure function of the two inputs, so \
         the same pair of texts always produces the same answer.",
    ),
    (
        "watch",
        "Watch a URL for changes.",
        "Create, list, check, pause, resume or delete a job. There is no daemon loop — a check runs \
         when asked, or when another tool call notices the job is overdue, and every mutation \
         carries a `notice` saying so.",
    ),
];

/// The error statuses every operation documents. A closed set, enumerated because a generated client
/// turns it into an error enum, and a client that knows only two of them throws on the third.
const ERROR_STATUS_CODES: &[&str] = &[
    "400", "401", "403", "404", "405", "413", "429", "500", "501", "502", "503", "504",
];

const STATUS_MAPPING_NOTE: &str = "Error responses share the ErrorEnvelope shape. Status classes are \
     coarse and keyed on exact reason/stage codes, never a free-text scan: 400 invalid input / \
     over-cap / semantic-validation; 401 missing or invalid bearer token; 403 host or origin \
     rejected; 404 no such route; 405 wrong method; 413 body over the size cap; 429 too many \
     in-flight requests; 500 internal error; 501 route not implemented; 502 upstream fetch failure \
     or a search whose `status` is `failed`; 503 a subsystem is unavailable; 504 the route deadline \
     elapsed. A 504 does not cancel the underlying work. A degraded-but-successful result stays 200 \
     with honest fields (e.g. a `warning`) rather than an error status.";

const ERROR_ENVELOPE_REF: &str = "#/components/schemas/ErrorEnvelope";

fn docs_for(tool: &str) -> (&'static str, &'static str) {
    TOOL_DOCS
        .iter()
        .find(|(name, _, _)| *name == tool)
        .map(|(_, summary, description)| (*summary, *description))
        .unwrap_or((
            "A tool.",
            "This tool has no documented summary, which is a defect in the document rather than a \
             property of the tool.",
        ))
}

/// The optional-security pair every operation carries.
///
/// The empty object comes first: a token is optional, and a deployment without one still answers
/// these routes. Listing only `bearerAuth` would make a generated client send a header a
/// token-less server ignores — and refuse to run when it has no token.
fn optional_bearer() -> Value {
    json!([{}, {"bearerAuth": []}])
}

// ---------------------------------------------------------------- schemas

/// Resolve `$ref`s against a schema's own `$defs`, in place.
///
/// `schemars` emits a tree of definitions with a pointer at the root. A request body that is *only*
/// a pointer is a schema no client can generate a request from, so the definitions are inlined.
///
/// Depth-limited rather than cycle-detecting: a parameter type that referred to itself is a schema
/// nobody could generate from either, and a runaway expansion should trip loudly.
fn inline_refs(node: &mut Value, definitions: &Map<String, Value>, depth: usize) {
    const MAX_DEPTH: usize = 12;
    if depth > MAX_DEPTH {
        return;
    }
    if let Some(name) = node
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|reference| reference.strip_prefix("#/$defs/"))
        && let Some(definition) = definitions.get(name).cloned()
    {
        // Keep the field's own doc comment: it is the sentence a client's users will read.
        let description = node.get("description").cloned();
        *node = definition;
        if let (Some(description), Some(object)) = (description, node.as_object_mut()) {
            object.insert("description".to_string(), description);
        }
        inline_refs(node, definitions, depth + 1);
        return;
    }
    match node {
        Value::Object(map) => {
            for child in map.values_mut() {
                inline_refs(child, definitions, depth + 1);
            }
        }
        Value::Array(items) => {
            for child in items {
                inline_refs(child, definitions, depth + 1);
            }
        }
        _ => {}
    }
}

/// Turn a `schemars` output into a reference-free schema.
fn flatten(mut schema: Value) -> Value {
    let definitions = schema
        .get("$defs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    // The root is either the `$defs` pointer (`{"root": {...}}` for a struct) or already an object.
    if let Some(root) = schema.get_mut("root") {
        schema = root.take();
    }
    inline_refs(&mut schema, &definitions, 0);
    if let Some(object) = schema.as_object_mut() {
        // A leftover `$defs` would be dead weight in a request body once every pointer is gone.
        object.remove("$defs");
        // `schemars` adds a `title` naming the Rust type. That is an implementation detail leaking
        // into a wire contract, and OpenAPI viewers render it as the schema's name.
        object.remove("title");
    }
    schema
}

/// Everything the request schema for one tool needs, in one step.
fn request_schema_for(tool: &str) -> Value {
    let generated = match tool {
        "search" => serde_json::to_value(schemars::schema_for!(ferret_mcp::SearchParams)),
        "fetch" => serde_json::to_value(schemars::schema_for!(ferret_mcp::FetchParams)),
        "extract" => serde_json::to_value(schemars::schema_for!(ferret_mcp::ExtractParams)),
        "crawl" => serde_json::to_value(schemars::schema_for!(ferret_mcp::CrawlParams)),
        "diff" => serde_json::to_value(schemars::schema_for!(ferret_mcp::DiffParams)),
        "find_similar" => serde_json::to_value(schemars::schema_for!(ferret_mcp::SimilarParams)),
        "cache" => serde_json::to_value(schemars::schema_for!(ferret_mcp::CacheParams)),
        "watch" => serde_json::to_value(schemars::schema_for!(ferret_mcp::WatchParams)),
        _ => Ok(json!({"type": "object"})),
    };
    let mut schema = flatten(generated.unwrap_or_else(|_| json!({"type": "object"})));
    inject_clamp_bounds(tool, &mut schema);
    schema
}

/// Put the serve-mode bounds into the served request schema.
///
/// The bounds come from the same table the router enforces, so a generated client cannot construct a
/// request this server would refuse.
fn inject_clamp_bounds(tool: &str, schema: &mut Value) {
    let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return;
    };
    for clamp in CLAMP_TABLE.iter().filter(|c| c.tool == tool) {
        let Some(field) = properties.get_mut(clamp.field) else {
            continue;
        };
        if !clamp.is_array {
            field["maximum"] = json!(clamp.max);
            continue;
        }
        // A union (`string | string[]`) carries the bound on its array arm: a maximum item count on
        // the property would bound a string's "items", which is not a thing.
        match field.get_mut("anyOf").and_then(Value::as_array_mut) {
            Some(branches) => {
                let mut placed = false;
                for branch in branches.iter_mut() {
                    if branch.get("type") == Some(&json!("array")) {
                        branch["maxItems"] = json!(clamp.max);
                        placed = true;
                    }
                }
                if !placed {
                    field["maxItems"] = json!(clamp.max);
                }
            }
            None => field["maxItems"] = json!(clamp.max),
        }
    }
}

/// The success schema for one tool: the wire type the handler actually serialises.
///
/// This is the whole point of the module. A hand-written field list is a second description of the
/// payload, and the day a handler gains a field the document is wrong in a way no test notices — the
/// schema still validates, there is simply less in the API than in the product.
fn response_schema_for(tool: &str) -> Value {
    let generated = match tool {
        "search" => serde_json::to_value(schemars::schema_for!(
            ferret_core::types::search::SearchOutput
        )),
        "fetch" => serde_json::to_value(schemars::schema_for!(
            ferret_core::types::fetch::FetchOutput
        )),
        "crawl" => serde_json::to_value(schemars::schema_for!(
            ferret_core::types::crawl::CrawlOutput
        )),
        "cache" => serde_json::to_value(schemars::schema_for!(
            ferret_core::types::cache::CacheOutput
        )),
        "extract" => serde_json::to_value(schemars::schema_for!(
            ferret_core::types::extract::ExtractOutput
        )),
        "find_similar" => serde_json::to_value(schemars::schema_for!(
            ferret_core::types::find_similar::FindSimilarOutput
        )),
        "diff" => serde_json::to_value(schemars::schema_for!(ferret_core::types::diff::DiffOutput)),
        "watch" => serde_json::to_value(schemars::schema_for!(
            ferret_core::types::watch::WatchOutput
        )),
        _ => Ok(json!({"type": "object", "additionalProperties": true})),
    };
    let mut schema = flatten(generated.unwrap_or_else(|_| json!({"type": "object"})));
    // The payload is free to grow: a client that breaks when a server adds a field breaks on every
    // improvement. The document names what a caller can rely on and forbids nothing.
    if let Some(object) = schema.as_object_mut() {
        object.insert("additionalProperties".to_string(), Value::Bool(true));
    }
    schema
}

// ---------------------------------------------------------------- assembly

/// One error response, for every status in the closed set.
fn error_response() -> Value {
    json!({
        "description": STATUS_MAPPING_NOTE,
        "content": {
            "application/json": { "schema": { "$ref": ERROR_ENVELOPE_REF } }
        },
    })
}

fn tool_operation(tool: &str) -> Value {
    let (summary, description) = docs_for(tool);
    let mut responses = Map::new();
    responses.insert(
        "200".to_string(),
        json!({
            "description": format!("Successful {tool} result."),
            "content": { "application/json": { "schema": response_schema_for(tool) } },
        }),
    );
    for code in ERROR_STATUS_CODES {
        responses.insert((*code).to_string(), error_response());
    }
    json!({
        "operationId": tool,
        "summary": summary,
        "description": description,
        "security": optional_bearer(),
        "requestBody": {
            "required": true,
            "content": { "application/json": { "schema": request_schema_for(tool) } },
        },
        "responses": Value::Object(responses),
    })
}

/// A GET that returns a document, with the same security and error set as a tool route.
fn document_operation(
    operation_id: &str,
    summary: &str,
    description: &str,
    response: Value,
) -> Value {
    let mut responses = Map::new();
    responses.insert(
        "200".to_string(),
        json!({
            "description": format!("{summary}"),
            "content": { "application/json": { "schema": response } },
        }),
    );
    for code in ERROR_STATUS_CODES {
        responses.insert((*code).to_string(), error_response());
    }
    json!({
        "operationId": operation_id,
        "summary": summary,
        "description": description,
        "security": optional_bearer(),
        "responses": Value::Object(responses),
    })
}

fn build_paths() -> Map<String, Value> {
    let mut paths = Map::new();

    for tool in TOOLS {
        paths.insert(
            format!("/v1/{tool}"),
            json!({ "post": tool_operation(tool) }),
        );
    }

    // The OpenAPI document describes *this* document. One operation, two paths: both spellings are
    // in use, and a client that guesses wrong should not get a 404.
    let self_description = document_operation(
        "getOpenApi",
        "The served OpenAPI 3.1 document.",
        "Returns this document. Also available at /v1/openapi.json (identical body).",
        json!({"type": "object", "additionalProperties": true}),
    );
    paths.insert(
        "/openapi.json".to_string(),
        json!({ "get": self_description }),
    );
    paths.insert(
        "/v1/openapi.json".to_string(),
        json!({ "get": self_description }),
    );

    let index = document_operation(
        "listTools",
        "Discovery index of the available tools and their endpoints.",
        "Returns an array of { name, description, endpoint } for every tool.",
        json!({
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "description": {"type": "string"},
                    "endpoint": {"type": "string"},
                },
                "required": ["name", "description", "endpoint"],
            },
        }),
    );
    paths.insert("/v1/tools".to_string(), json!({ "get": index }));

    paths
}

/// The served OpenAPI 3.1 document.
///
/// Built per request rather than memoised: it is a few hundred kilobytes of construction, a handful
/// of requests a day does not need a cache, and a cached document is one more thing that can
/// disagree with the router. The part that must not drift — the bounds — is prevented by reading the
/// enforcing table, not by remembering to regenerate.
pub fn document() -> Value {
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "webferret REST API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": format!(
                "Local-first web intelligence over REST. Exposes the webferret tools — {} — as \
                 POST /v1/{{tool}} endpoints. Results are structured JSON. Core work (search / \
                 fetch / crawl / extract / cache) needs no API keys; a managed Chrome for Testing \
                 build handles JS-rendered pages. No language model is involved anywhere.",
                TOOLS.join(", ")
            ),
        },
        "servers": [{"url": "/", "description": "This webferret serve instance."}],
        "components": {
            "securitySchemes": {
                "bearerAuth": {
                    "type": "http",
                    "scheme": "bearer",
                    "description": "Optional bearer token. Applies only when the operator configures \
                                    FERRET_API_TOKEN (or FERRET_API_TOKEN_FILE). When unset on a \
                                    loopback bind the API is open; security is therefore listed as \
                                    optional per path.",
                },
            },
            "schemas": {
                "ErrorEnvelope": {
                    "type": "object",
                    "description": STATUS_MAPPING_NOTE,
                    "properties": {
                        "ok": {"type": "boolean", "enum": [false]},
                        "error": {"type": "string"},
                        "error_reason": {"type": "string"},
                        "stage": {"type": "string"},
                        "hint": {"type": "string"},
                    },
                    "required": ["ok", "error", "error_reason"],
                },
            },
        },
        "security": optional_bearer(),
        "paths": Value::Object(build_paths()),
    })
}

/// The `/v1/tools` discovery payload.
pub fn tools_index() -> Value {
    Value::Array(
        TOOLS
            .iter()
            .map(|tool| {
                let (summary, _) = docs_for(tool);
                json!({
                    "name": tool,
                    "description": summary,
                    "endpoint": format!("/v1/{tool}"),
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(value: &Value) -> std::collections::BTreeSet<String> {
        value
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default()
    }

    #[test]
    fn the_document_has_exactly_the_six_top_level_keys() {
        let doc = document();
        assert_eq!(keys(&doc).len(), 6);
        for key in [
            "openapi",
            "info",
            "servers",
            "components",
            "security",
            "paths",
        ] {
            assert!(doc.get(key).is_some(), "missing {key}");
        }
        assert_eq!(doc["openapi"], "3.1.0");
        assert_eq!(doc["security"], json!([{}, {"bearerAuth": []}]));
    }

    #[test]
    fn every_tool_is_a_post_and_the_three_documents_are_gets() {
        let doc = document();
        for tool in TOOLS {
            let path = &doc["paths"][format!("/v1/{tool}")];
            assert_eq!(keys(path), ["post"].iter().map(|s| s.to_string()).collect());
            assert_eq!(path["post"]["operationId"], *tool);
        }
        for path in ["/openapi.json", "/v1/openapi.json", "/v1/tools"] {
            assert_eq!(
                keys(&doc["paths"][path]),
                ["get"].iter().map(|s| s.to_string()).collect(),
                "{path}"
            );
        }
    }

    #[test]
    fn the_path_set_is_the_tool_set_plus_three_documents() {
        let doc = document();
        let paths: std::collections::BTreeSet<String> = keys(&doc["paths"]);
        assert_eq!(paths.len(), TOOLS.len() + 3);
        for tool in TOOLS {
            assert!(paths.contains(&format!("/v1/{tool}")));
        }
    }

    #[test]
    fn every_operation_documents_the_whole_error_set() {
        let doc = document();
        for tool in TOOLS {
            let responses = &doc["paths"][format!("/v1/{tool}")]["post"]["responses"];
            assert!(responses.get("200").is_some(), "{tool} has no 200");
            for code in ERROR_STATUS_CODES {
                assert!(responses.get(*code).is_some(), "{tool} is missing {code}");
            }
            // And nothing outside the closed set: a status a client cannot map is worse than none.
            assert_eq!(keys(responses).len(), ERROR_STATUS_CODES.len() + 1);
        }
    }

    #[test]
    fn each_error_response_points_at_the_shared_envelope() {
        let doc = document();
        let schema = &doc["paths"]["/v1/fetch"]["post"]["responses"]["502"]["content"]["application/json"]
            ["schema"];
        assert_eq!(schema["$ref"], ERROR_ENVELOPE_REF);
    }

    #[test]
    fn the_envelope_schema_requires_its_three_keys_and_forbids_ok_true() {
        let doc = document();
        let envelope = &doc["components"]["schemas"]["ErrorEnvelope"];
        let required: Vec<&str> = envelope["required"]
            .as_array()
            .expect("required")
            .iter()
            .map(|v| v.as_str().unwrap_or_default())
            .collect();
        assert_eq!(required, vec!["ok", "error", "error_reason"]);
        assert_eq!(envelope["properties"]["ok"]["enum"], json!([false]));
    }

    #[test]
    fn every_tool_operation_lists_the_optional_security_pair() {
        let doc = document();
        for tool in TOOLS {
            assert_eq!(
                doc["paths"][format!("/v1/{tool}")]["post"]["security"],
                json!([{}, {"bearerAuth": []}]),
                "{tool}"
            );
        }
        // The document GETs are behind the same gate, so they say the same thing.
        assert_eq!(
            doc["paths"]["/v1/tools"]["get"]["security"],
            json!([{}, {"bearerAuth": []}])
        );
    }

    #[test]
    fn every_tool_has_documented_copy() {
        for tool in TOOLS {
            assert!(
                TOOL_DOCS.iter().any(|(name, _, _)| name == tool),
                "{tool} has no row in TOOL_DOCS"
            );
            let (summary, description) = docs_for(tool);
            assert!(!summary.is_empty());
            assert!(!description.is_empty());
            // A summary is a line, not a paragraph: the index is a list a human scans.
            assert!(!summary.contains('\n'), "{tool}'s summary spans lines");
        }
        // And no row describes a tool that is not served.
        for (name, _, _) in TOOL_DOCS {
            assert!(TOOLS.contains(name), "TOOL_DOCS describes unserved {name}");
        }
    }

    #[test]
    fn the_served_bounds_are_the_enforced_ones() {
        let doc = document();
        let crawl = &doc["paths"]["/v1/crawl"]["post"]["requestBody"]["content"]["application/json"]
            ["schema"]["properties"];
        assert_eq!(crawl["max_pages"]["maximum"], 200);
        assert_eq!(crawl["max_depth"]["maximum"], 5);
        // A union-typed field carries its bound on the array arm.
        let query = &doc["paths"]["/v1/search"]["post"]["requestBody"]["content"]["application/json"]
            ["schema"]["properties"]["query"];
        let bounded = query["anyOf"]
            .as_array()
            .map(|branches| {
                branches
                    .iter()
                    .any(|b| b.get("maxItems") == Some(&json!(10)))
            })
            .unwrap_or(false);
        assert!(bounded, "{query}");
    }

    #[test]
    fn the_request_schemas_are_reference_free() {
        // A body that is only `{"$ref": ...}` is a schema no client can generate a request from.
        let doc = document();
        for tool in TOOLS {
            let schema = &doc["paths"][format!("/v1/{tool}")]["post"]["requestBody"]["content"]["application/json"]
                ["schema"];
            assert!(schema.get("$ref").is_none(), "{tool} is a bare reference");
            assert!(schema.get("$defs").is_none(), "{tool} leaves $defs behind");
            assert!(
                schema.get("title").is_none(),
                "{tool} leaks a Rust type name"
            );
        }
    }

    #[test]
    fn the_response_schemas_come_from_the_wire_types() {
        let doc = document();
        // A field the handler emits, taken from the generated type rather than a list here.
        let diff = &doc["paths"]["/v1/diff"]["post"]["responses"]["200"]["content"]["application/json"]
            ["schema"];
        // `Option<String>` in OpenAPI 3.1 is a type array, not a nullable keyword — `schemars`
        // emits the modern form and the document passes it through rather than rewriting it.
        let unified = &diff["properties"]["unified_diff"]["type"];
        let is_string = unified == "string"
            || unified
                .as_array()
                .is_some_and(|types| types.contains(&json!("string")));
        assert!(is_string, "{unified}");
        assert!(diff["properties"]["summary"].is_object());
        // Free to grow: a client that breaks on a new field breaks on every improvement.
        assert_eq!(diff["additionalProperties"], json!(true));
        // And the request type's required field survives the flattening.
        let fetch = &doc["paths"]["/v1/fetch"]["post"]["requestBody"]["content"]["application/json"]
            ["schema"];
        assert!(
            fetch["required"]
                .as_array()
                .is_some_and(|r| r.contains(&json!("url"))),
            "{fetch}"
        );
    }

    #[test]
    fn the_index_lists_every_tool_with_an_endpoint_built_from_its_name() {
        let index = tools_index();
        let items = index.as_array().expect("an array");
        assert_eq!(items.len(), TOOLS.len());
        for (item, tool) in items.iter().zip(TOOLS.iter()) {
            assert_eq!(item["name"], *tool);
            assert_eq!(item["endpoint"], format!("/v1/{tool}"));
            assert!(!item["description"].as_str().unwrap_or("").is_empty());
            assert_eq!(keys(item).len(), 3, "no extra keys");
        }
    }

    #[test]
    fn the_two_document_paths_serve_the_same_operation() {
        let doc = document();
        assert_eq!(
            doc["paths"]["/openapi.json"],
            doc["paths"]["/v1/openapi.json"]
        );
    }
}
