//! The two documents a client discovers the API with: `/v1/tools` and `/openapi.json`.
//!
//! Transcribed from the reference's `daemon/rest/openapi.ts`. The rule that file states is the one
//! worth keeping: **the served bounds cannot drift from the enforced ones**, so the request schemas
//! are built from the same sources as the router — `schemars`'s view of the MCP parameter types (the
//! same types the MCP surface registers) and [`crate::limits::CLAMP_TABLE`] (the same table the
//! router enforces).
//!
//! # Where this document deliberately differs
//!
//! * `info.title` says `webferret`, and `info.version` is this build's version.
//! * The description lists the tools this build serves, in its own words.
//! * Per-tool response schemas name the fields this port's payloads carry, taken from
//!   `contracts/fields.md` — so a generated client sees the documented top-level fields rather than
//!   the reference's.
//!
//! Everything else — path set, methods, the `security` pair, the error-envelope schema, the status
//! list on each response — is the reference's, because it is what a client parses.

use serde_json::{Map, Value, json};

use crate::limits::CLAMP_TABLE;
use crate::router::TOOLS;

/// The documented, stable top-level fields of each tool's success payload.
///
/// `additionalProperties: true` beneath — these are the fields a caller can rely on, not an
/// exhaustive projection, and a payload that grows a field must not invalidate a client.
const RESPONSE_FIELDS: &[(&str, &[(&str, &str)])] = &[
    (
        "search",
        &[
            ("results", "array"),
            ("query", "string"),
            ("engines_used", "array"),
            ("total_time_ms", "number"),
            ("response_time_ms", "number"),
            ("evidence", "array"),
            ("citations", "array"),
            ("highlights", "array"),
            ("answer", "string"),
            ("warning", "string"),
            ("error", "string"),
            ("status", "string"),
            ("reason", "string"),
        ],
    ),
    (
        "fetch",
        &[
            ("url", "string"),
            ("title", "string"),
            ("markdown", "string"),
            ("metadata", "object"),
            ("links", "array"),
            ("images", "array"),
            ("cached", "boolean"),
            ("fetch_method", "string"),
            ("http_status", "number"),
            ("site_data", "object"),
            ("evidence", "array"),
            ("response_time_ms", "number"),
            ("error", "string"),
        ],
    ),
    (
        "crawl",
        &[
            ("pages", "array"),
            ("total_found", "number"),
            ("crawled", "number"),
            ("links", "array"),
            ("urls", "array"),
            ("sitemap_found", "boolean"),
            ("response_time_ms", "number"),
            ("error", "string"),
        ],
    ),
    (
        "cache",
        &[
            ("results", "array"),
            ("stats", "object"),
            ("cleared", "number"),
            ("changes", "array"),
            ("error", "string"),
        ],
    ),
    (
        "extract",
        &[
            ("data", "object"),
            ("source_url", "string"),
            ("mode", "string"),
            ("warnings", "array"),
            ("truncated", "boolean"),
            ("response_time_ms", "number"),
            ("error", "string"),
        ],
    ),
    (
        "find_similar",
        &[
            ("results", "array"),
            ("method", "string"),
            ("cache_hits", "number"),
            ("search_hits", "number"),
            ("embedding_available", "boolean"),
            ("cold_start", "string"),
            ("total_time_ms", "number"),
            ("response_time_ms", "number"),
            ("error", "string"),
        ],
    ),
    (
        "research",
        &[
            ("report", "string"),
            ("citations", "array"),
            ("sources", "array"),
            ("sub_queries", "array"),
            ("depth", "string"),
            ("total_time_ms", "number"),
            ("sampling_supported", "boolean"),
            ("brief", "object"),
            ("response_time_ms", "number"),
            ("error", "string"),
        ],
    ),
    (
        "agent",
        &[
            ("result", "string"),
            ("sources", "array"),
            ("pages_fetched", "number"),
            ("steps", "array"),
            ("total_time_ms", "number"),
            ("sampling_supported", "boolean"),
            ("warning", "string"),
            ("response_time_ms", "number"),
            ("error", "string"),
        ],
    ),
    (
        "diff",
        &[
            ("changed", "boolean"),
            ("unified_diff", "string"),
            ("hunks", "array"),
            ("summary", "object"),
            ("truncated", "boolean"),
        ],
    ),
    (
        "watch",
        &[
            ("job", "object"),
            ("jobs", "array"),
            ("changes_since_last", "array"),
            ("notice", "string"),
        ],
    ),
];

const STATUS_MAPPING_NOTE: &str = "Error responses share the ErrorEnvelope shape. Status classes are coarse and keyed on exact \
     reason/stage codes, never a free-text scan: 400 invalid input / over-cap / semantic-validation; \
     401 missing or invalid bearer token; 403 host or origin rejected; 404 no such route; 405 wrong \
     method; 413 body over the size cap; 429 too many in-flight requests; 500 internal error; 501 \
     route not implemented; 502 upstream fetch failure or a search whose `status` is `failed`; 503 a \
     subsystem is unavailable; 504 the route deadline elapsed. A 504 does not cancel the underlying \
     work. A degraded-but-successful result stays 200 with honest fields (e.g. a `warning`) rather \
     than an error status.";

fn error_status_codes() -> &'static [&'static str] {
    &[
        "400", "401", "403", "404", "405", "413", "429", "500", "501", "502", "503", "504",
    ]
}

/// The request schema for one tool: `schemars`'s view of the MCP parameter type, with the serve-mode
/// clamp bounds injected so the served schema cannot promise a request the router rejects.
fn request_schema_for(tool: &str) -> Value {
    let mut schema = match tool {
        "search" => serde_json::to_value(schemars::schema_for!(ferret_mcp::SearchParams)),
        "fetch" => serde_json::to_value(schemars::schema_for!(ferret_mcp::FetchParams)),
        "extract" => serde_json::to_value(schemars::schema_for!(ferret_mcp::ExtractParams)),
        "crawl" => serde_json::to_value(schemars::schema_for!(ferret_mcp::CrawlParams)),
        "diff" => serde_json::to_value(schemars::schema_for!(ferret_mcp::DiffParams)),
        "find_similar" => serde_json::to_value(schemars::schema_for!(ferret_mcp::SimilarParams)),
        "cache" => serde_json::to_value(schemars::schema_for!(ferret_mcp::CacheParams)),
        "watch" => serde_json::to_value(schemars::schema_for!(ferret_mcp::WatchParams)),
        "research" => serde_json::to_value(schemars::schema_for!(ferret_mcp::ResearchParams)),
        "agent" => serde_json::to_value(schemars::schema_for!(ferret_mcp::AgentParams)),
        _ => Ok(json!({"type": "object"})),
    }
    .unwrap_or_else(|_| json!({"type": "object"}));

    // `schemars` emits `$ref` + `$defs`: the struct itself is under `$defs` and the root is a
    // pointer at it. A served request body wants the object in place — a client generating a request
    // from `{"$ref": "#/$defs/SearchParams"}` with no `$defs` in the document has no schema at all —
    // so every reference is resolved before the clamps are injected.
    if let Some(root) = schema.get_mut("root") {
        schema = root.take();
    }
    let document = schema.clone();
    inline_refs(&mut schema, &document, 0);

    if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        for clamp in CLAMP_TABLE.iter().filter(|c| c.tool == tool) {
            let Some(field) = props.get_mut(clamp.field) else {
                continue;
            };
            if clamp.is_array {
                // The field may be a union (`query: string | string[]`); the bound lives on the
                // array branch, because the string branch has no items to count.
                if let Some(branches) = field.get_mut("anyOf").and_then(Value::as_array_mut) {
                    for branch in branches {
                        if branch.get("type") == Some(&json!("array")) {
                            branch["maxItems"] = json!(clamp.max);
                        }
                    }
                } else {
                    field["maxItems"] = json!(clamp.max);
                }
            } else {
                field["maximum"] = json!(clamp.max);
            }
        }
    }
    schema
}

/// Resolve `$ref`s against the document's own `$defs`, in place.
///
/// Depth-limited rather than cycle-detecting: a parameter type that referred to itself would be a
/// schema no client could generate a request from anyway, and a runaway expansion is a bug worth
/// tripping over loudly rather than silently truncating.
fn inline_refs(node: &mut Value, document: &Value, depth: usize) {
    const MAX_DEPTH: usize = 12;
    if depth > MAX_DEPTH {
        return;
    }
    let defs = document.get("$defs").cloned();
    let resolve = |node: &mut Value| {
        let Some(reference) = node.get("$ref").and_then(Value::as_str) else {
            return false;
        };
        let Some(name) = reference.strip_prefix("#/$defs/") else {
            return false;
        };
        let Some(definition) = defs.as_ref().and_then(|d| d.get(name)).cloned() else {
            return false;
        };
        let description = node.get("description").cloned();
        *node = definition;
        // Keep the field's own doc comment: it is the sentence a client's users will read.
        if let (Some(description), Some(object)) = (description, node.as_object_mut()) {
            object.insert("description".to_string(), description);
        }
        true
    };
    if resolve(node) {
        inline_refs(node, document, depth + 1);
        return;
    }
    match node {
        Value::Object(map) => {
            for (_, child) in map.iter_mut() {
                inline_refs(child, document, depth + 1);
            }
        }
        Value::Array(items) => {
            for child in items {
                inline_refs(child, document, depth + 1);
            }
        }
        _ => {}
    }
}

fn response_schema_for(tool: &str) -> Value {
    let fields = RESPONSE_FIELDS
        .iter()
        .find(|(name, _)| *name == tool)
        .map(|(_, fields)| *fields)
        .unwrap_or(&[]);
    let mut properties = Map::new();
    for (field, kind) in fields {
        properties.insert(field.to_string(), json!({"type": kind}));
    }
    json!({
        "type": "object",
        "properties": Value::Object(properties),
        "additionalProperties": true,
    })
}

fn error_responses() -> Map<String, Value> {
    let mut out = Map::new();
    for code in error_status_codes() {
        out.insert(
            code.to_string(),
            json!({
                "description": STATUS_MAPPING_NOTE,
                "content": { "application/json": { "schema": { "$ref": "#/components/schemas/ErrorEnvelope" } } },
            }),
        );
    }
    out
}

fn summary_for(tool: &str) -> &'static str {
    match tool {
        "search" => "Search the web across public engines.",
        "fetch" => "Fetch one URL as clean markdown.",
        "crawl" => "Crawl one origin, robots-aware.",
        "cache" => "The local cache as a surface.",
        "extract" => "Structured extraction from one URL.",
        "find_similar" => "Find pages similar to a URL or a concept.",
        "research" => "Research a question into a cited brief.",
        "agent" => "Gather data for a prompt and report what was found.",
        "diff" => "Compare two texts and report what changed.",
        "watch" => "Watch a URL for changes.",
        _ => "A tool.",
    }
}

fn description_for(tool: &str) -> String {
    let base = match tool {
        "search" => {
            "Multi-engine search with weighted rank fusion. Never fetches page bodies. A \
                     response whose `status` is `failed` is a 502 that still carries `results`, \
                     `reason` and `engine_telemetry`."
        }
        "fetch" => {
            "Fetches one URL through the ladder (cache, plain HTTP) and reports which rung \
                    served the bytes. A `browser_unavailable` failure means this host cannot \
                    render, not that the page is broken."
        }
        "crawl" => {
            "Breadth- or depth-first from a seed, same-origin only, robots.txt respected, \
                    bounded by depth and page count."
        }
        "cache" => {
            "Full-text search over stored pages, counts, a filtered clear, and a change \
                    check. Reads never touch the network; `check_changes` does."
        }
        "extract" => {
            "`metadata`, `selector` and `tables` are implemented. `schema`, `structured` \
                      and `brand` are not, and say so rather than returning a different shape."
        }
        "find_similar" => {
            "Full-text over the local cache fused by reciprocal rank with a web \
                           search. `embedding_available` is always false in this build: there is \
                           no embedding index."
        }
        "research" => {
            "Decompose, fan out, gate the sources, and return a cited brief. No LLM is \
                       involved and `sampling_supported` says so."
        }
        "agent" => {
            "Plan searches, fetch pages, report one quotable piece of evidence per source. \
                    No LLM: `sampling_supported` is always false, so a caller can tell prose \
                    composed by a model from prose assembled by a program."
        }
        "diff" => {
            "A unified diff, hunks, or a summary. Runs offline: a pure function of the two \
                   inputs."
        }
        "watch" => {
            "Create, list, check, pause, resume or delete a job. There is no daemon loop — a \
                    check runs when asked, or when another tool call notices it is overdue."
        }
        _ => "A tool.",
    };
    format!("{base}\n\n{STATUS_MAPPING_NOTE}")
}

fn build_paths() -> Map<String, Value> {
    let mut paths = Map::new();
    for tool in TOOLS {
        let mut responses = Map::new();
        responses.insert(
            "200".to_string(),
            json!({
                "description": format!("Successful {tool} result."),
                "content": { "application/json": { "schema": response_schema_for(tool) } },
            }),
        );
        for (code, value) in error_responses() {
            responses.insert(code, value);
        }
        paths.insert(
            format!("/v1/{tool}"),
            json!({
                "post": {
                    "operationId": tool,
                    "summary": summary_for(tool),
                    "description": description_for(tool),
                    "security": [{}, {"bearerAuth": []}],
                    "requestBody": {
                        "required": true,
                        "content": { "application/json": { "schema": request_schema_for(tool) } },
                    },
                    "responses": Value::Object(responses),
                }
            }),
        );
    }

    let openapi_path = json!({
        "get": {
            "operationId": "getOpenApi",
            "summary": "The served OpenAPI 3.1 document.",
            "description": "Returns this document. Also available at /v1/openapi.json (identical body).",
            "security": [{}, {"bearerAuth": []}],
            "responses": {
                "200": {
                    "description": "The OpenAPI 3.1 document.",
                    "content": { "application/json": { "schema": {"type": "object", "additionalProperties": true} } },
                },
            },
        }
    });
    paths.insert("/openapi.json".to_string(), openapi_path.clone());
    paths.insert("/v1/openapi.json".to_string(), openapi_path);

    paths.insert(
        "/v1/tools".to_string(),
        json!({
            "get": {
                "operationId": "listTools",
                "summary": "Discovery index of the available tools and their endpoints.",
                "description": "Returns an array of { name, description, endpoint } for every tool.",
                "security": [{}, {"bearerAuth": []}],
                "responses": {
                    "200": {
                        "description": "Tool discovery index.",
                        "content": { "application/json": { "schema": {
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
                        } } },
                    },
                },
            }
        }),
    );
    paths
}

/// The served OpenAPI 3.1 document.
///
/// Built on every call rather than memoised: it is a few hundred kilobytes of `json!` and a server
/// that answers `/openapi.json` a handful of times a day does not need to cache it. The reference
/// memoises because its assembly reads `package.json`; this one reads compile-time constants.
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
                 build handles JS-rendered pages. No language model is involved anywhere: research \
                 returns a cited brief and agent returns a listing, both saying so in \
                 `sampling_supported`.",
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
        "security": [{}, {"bearerAuth": []}],
        "paths": Value::Object(build_paths()),
    })
}

/// The `/v1/tools` discovery payload: `[{name, description, endpoint}]`.
pub fn tools_index() -> Value {
    Value::Array(
        TOOLS
            .iter()
            .map(|tool| {
                json!({
                    "name": tool,
                    "description": summary_for(tool),
                    "endpoint": format!("/v1/{tool}"),
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_document_has_the_reference_s_top_level_shape() {
        let doc = document();
        // A set: JSON objects are unordered, and the document's order is the reference's JS
        // insertion order which no JSON parser guarantees.
        let keys: std::collections::BTreeSet<&String> = doc.as_object().unwrap().keys().collect();
        for key in [
            "openapi",
            "info",
            "servers",
            "components",
            "security",
            "paths",
        ] {
            assert!(keys.contains(&key.to_string()), "missing {key}");
        }
        assert_eq!(keys.len(), 6);
        assert_eq!(doc["openapi"], "3.1.0");
        assert_eq!(doc["security"], json!([{}, {"bearerAuth": []}]));
    }

    #[test]
    fn every_tool_route_is_a_post_and_the_two_documents_are_gets() {
        let doc = document();
        for tool in TOOLS {
            let path = &doc["paths"][format!("/v1/{tool}")];
            assert!(path.get("post").is_some(), "{tool}");
            assert!(path.get("get").is_none(), "{tool}");
            assert_eq!(path["post"]["operationId"], *tool);
        }
        assert!(doc["paths"]["/v1/tools"]["get"].is_object());
        assert!(doc["paths"]["/openapi.json"]["get"].is_object());
        assert!(doc["paths"]["/v1/openapi.json"]["get"].is_object());
    }

    #[test]
    fn every_route_lists_the_whole_error_status_set() {
        let doc = document();
        for tool in TOOLS {
            let responses = &doc["paths"][format!("/v1/{tool}")]["post"]["responses"];
            for code in error_status_codes() {
                assert!(responses.get(*code).is_some(), "{tool} missing {code}");
            }
        }
    }

    #[test]
    fn the_served_bounds_are_the_enforced_ones() {
        let doc = document();
        let crawl = &doc["paths"]["/v1/crawl"]["post"]["requestBody"]["content"]["application/json"]
            ["schema"]["properties"];
        assert_eq!(crawl["max_pages"]["maximum"], 200);
        assert_eq!(crawl["max_depth"]["maximum"], 5);
        let agent = &doc["paths"]["/v1/agent"]["post"]["requestBody"]["content"]["application/json"]
            ["schema"]["properties"];
        assert_eq!(agent["max_time_ms"]["maximum"], 240_000);
        // `search.query` is a union; the bound is on the array branch.
        let search = &doc["paths"]["/v1/search"]["post"]["requestBody"]["content"]["application/json"]
            ["schema"]["properties"]["query"];
        let bounded = search["anyOf"]
            .as_array()
            .map(|branches| {
                branches
                    .iter()
                    .any(|b| b.get("maxItems") == Some(&json!(10)))
            })
            .unwrap_or(false);
        assert!(bounded, "{search}");
    }

    #[test]
    fn the_request_schemas_are_the_registered_parameter_types() {
        let doc = document();
        // A required field the MCP surface also requires, taken from the same type.
        let diff = &doc["paths"]["/v1/diff"]["post"]["requestBody"]["content"]["application/json"]
            ["schema"];
        assert_eq!(diff["type"], "object");
        let research = &doc["paths"]["/v1/research"]["post"]["requestBody"]["content"]["application/json"]
            ["schema"];
        assert!(
            research["required"]
                .as_array()
                .is_some_and(|r| r.contains(&json!("question"))),
            "{research}"
        );
    }

    #[test]
    fn the_index_lists_every_tool_with_an_endpoint() {
        let index = tools_index();
        let items = index.as_array().expect("an array");
        assert_eq!(items.len(), TOOLS.len());
        for (item, tool) in items.iter().zip(TOOLS.iter()) {
            assert_eq!(item["name"], *tool);
            assert_eq!(item["endpoint"], format!("/v1/{tool}"));
            assert!(!item["description"].as_str().unwrap_or("").is_empty());
        }
    }

    #[test]
    fn the_envelope_schema_requires_its_three_keys() {
        let doc = document();
        let required = doc["components"]["schemas"]["ErrorEnvelope"]["required"]
            .as_array()
            .unwrap();
        for key in ["ok", "error", "error_reason"] {
            assert!(required.contains(&json!(key)), "{key}");
        }
    }
}
