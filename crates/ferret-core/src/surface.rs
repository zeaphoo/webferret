//! The three payload projections, in one place.
//!
//! The reference implements the `warning` -> `notice` rename inside its MCP content
//! builder and leaves the CLI formatter printing `warning` as-is, so two independent
//! pieces of code encode the same difference. Divergence D-3 records that this port
//! does it once. Everything here is pure: no I/O, no transport, just the reshape.
//!
//! The reshape helpers take and return `Value` rather than a struct, because two of
//! the fields they touch (`notice`, `answer`) are not on [`SearchOutput`] — they are
//! produced by the projection itself. Working on the serialised form is what makes
//! them directly testable instead of only reachable through a transport.

use serde_json::{Map, Value};

use crate::error::{StageEnvelope, ToolError};
use crate::types::SearchOutput;

/// Rename `warning` to `notice`, merging with an existing `notice`.
///
/// Merging rather than overwriting matters: a caller that reads only `notice` would
/// otherwise lose the ultra-fast cache-miss message as soon as any other warning
/// appeared alongside it.
pub fn rename_warning_to_notice(mut value: Value) -> Value {
    let Value::Object(ref mut map) = value else {
        return value;
    };

    let Some(warning) = map.remove("warning") else {
        return value;
    };

    let warning_text = match warning {
        Value::String(s) => s,
        other => other.to_string(),
    };
    if warning_text.is_empty() {
        return value;
    }

    let merged = match map.remove("notice") {
        Some(Value::String(existing)) if !existing.is_empty() => {
            format!("{existing} {warning_text}")
        }
        Some(Value::Null) | None => warning_text,
        Some(other) => format!(
            "{} {warning_text}",
            other.as_str().unwrap_or(&other.to_string())
        ),
    };
    map.insert("notice".to_string(), Value::String(merged));
    value
}

/// Move `answer` to `stream`, preserving every other field.
pub fn reshape_for_stream(mut value: Value) -> Value {
    let Value::Object(ref mut map) = value else {
        return value;
    };
    let stream = map
        .remove("answer")
        .unwrap_or_else(|| Value::String(String::new()));
    map.insert("stream".to_string(), stream);
    value
}

/// The MCP projection of a search payload.
pub fn search_for_mcp(payload: &SearchOutput) -> Value {
    rename_warning_to_notice(Value::Object(to_object(payload)))
}

/// The CLI projection: the payload as-is, `warning` included.
pub fn search_for_cli(payload: &SearchOutput) -> Value {
    Value::Object(to_object(payload))
}

/// The streaming projection.
pub fn search_for_stream(payload: &SearchOutput) -> Value {
    reshape_for_stream(rename_warning_to_notice(Value::Object(to_object(payload))))
}

/// The MCP failure projection: a stage envelope, never the tool payload.
pub fn failure_for_mcp(error: &ToolError) -> Value {
    let envelope: StageEnvelope = error.clone().into();
    serde_json::to_value(envelope).expect("stage envelope is always serializable")
}

fn to_object<T: serde::Serialize>(payload: &T) -> Map<String, Value> {
    match serde_json::to_value(payload) {
        Ok(Value::Object(map)) => map,
        // A payload that does not serialise to an object is a programming error,
        // not a caller error. Failing loudly beats returning `{}` and letting the
        // caller conclude the search found nothing.
        Ok(other) => panic!("payload did not serialise to an object: {other}"),
        Err(e) => panic!("payload failed to serialise: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enums::{SearchStatus, Vertical};
    use crate::types::search::{EnginePool, QueryUnderstanding};
    use serde_json::json;

    fn payload(warning: Option<&str>) -> SearchOutput {
        SearchOutput {
            status: SearchStatus::Ok,
            reason: None,
            results: Vec::new(),
            query: "q".into(),
            engines_used: Vec::new(),
            total_time_ms: 1,
            response_time_ms: 1,
            search_time_ms: 1,
            fetch_time_ms: 0,
            query_understanding: QueryUnderstanding {
                intent: Vertical::General,
                entities: Vec::new(),
                date_hint: None,
                language: "en".into(),
                is_brand_collision_prone: false,
                rewrites: Vec::new(),
                compound_terms: Vec::new(),
            },
            queries_executed: vec!["q".into()],
            engine_telemetry: Vec::new(),
            engine_warnings: Vec::new(),
            engine_pool: EnginePool {
                degraded: false,
                healthy: 0,
                reasons: None,
                total: 0,
            },
            evidence: None,
            citations: None,
            images: None,
            brand_collision_warning: None,
            warning: warning.map(str::to_string),
        }
    }

    #[test]
    fn the_cli_projection_keeps_warning() {
        let v = search_for_cli(&payload(Some("all engines failed")));
        assert_eq!(v.get("warning").unwrap(), "all engines failed");
        assert!(v.get("notice").is_none());
    }

    #[test]
    fn the_mcp_projection_renames_warning_to_notice() {
        let v = search_for_mcp(&payload(Some("all engines failed")));
        assert_eq!(v.get("notice").unwrap(), "all engines failed");
        assert!(
            v.get("warning").is_none(),
            "warning must not survive into MCP"
        );
    }

    #[test]
    fn an_existing_notice_is_merged_not_overwritten() {
        let v = rename_warning_to_notice(json!({
            "warning": "second",
            "notice": "first"
        }));
        assert_eq!(v.get("notice").unwrap(), "first second");
        assert!(v.get("warning").is_none());
    }

    #[test]
    fn no_warning_means_no_notice() {
        let v = search_for_mcp(&payload(None));
        assert!(v.get("notice").is_none());
    }

    #[test]
    fn an_empty_warning_does_not_create_a_notice() {
        let v = rename_warning_to_notice(json!({ "warning": "" }));
        assert!(v.get("notice").is_none());
    }

    #[test]
    fn the_stream_projection_moves_answer_to_stream() {
        let v = reshape_for_stream(json!({ "answer": "the answer", "query": "q" }));
        assert_eq!(v.get("stream").unwrap(), "the answer");
        assert!(v.get("answer").is_none());
        assert_eq!(v.get("query").unwrap(), "q", "other fields survive");
    }

    #[test]
    fn the_stream_projection_without_an_answer_still_produces_a_stream() {
        let v = reshape_for_stream(json!({ "query": "q" }));
        assert_eq!(v.get("stream").unwrap(), "");
    }

    #[test]
    fn the_full_stream_projection_applies_both_reshapes() {
        let mut value = serde_json::to_value(payload(Some("w"))).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .insert("answer".into(), json!("the answer"));
        let v = reshape_for_stream(rename_warning_to_notice(value));
        assert_eq!(v.get("stream").unwrap(), "the answer");
        assert_eq!(v.get("notice").unwrap(), "w");
        assert!(v.get("warning").is_none());
        assert!(v.get("answer").is_none());
    }

    #[test]
    fn a_failure_projects_to_a_stage_envelope_with_a_code() {
        let err = ToolError::new(
            crate::ErrorCode::BlockedByChallenge,
            crate::Stage::Fetch,
            "bot protection",
        );
        let v = failure_for_mcp(&err);
        assert_eq!(v.get("error").unwrap(), "blocked_by_challenge");
        assert_eq!(v.get("error_reason").unwrap(), "bot protection");
        assert_eq!(v.get("stage").unwrap(), "fetch");
        assert!(v.get("hint").is_none());
    }
}
