//! Generate the Rust type skeleton from `contracts/fields.json`.
//!
//! This is a bootstrap tool, not a permanent codegen pipeline: it emits a
//! structurally complete, compiling skeleton that a human then corrects
//! (`tasks.md` 2.1 → 2.2). Its value is completeness — no captured field can be
//! forgotten — and regenerability, not stylistic quality.
//!
//! The one non-obvious rule it encodes:
//!
//! **A field is conditional iff its presence is strictly below its parent's
//! presence.** Comparing presence to 100% instead would misclassify every field
//! inside a rarely-present object as conditional, and would miss the real
//! distinction between "this key is absent" and "this key is present and null".
//! `evidence[].section_heading` is `null | string` at 10% presence, exactly the
//! same 10% as `evidence[]` itself — so it is always present and nullable, not
//! conditional. `engine_telemetry[].error` at 46% under a 100% parent is
//! conditional.
//!
//! Usage: cargo run -p xtask --bin gen-types

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// Workspace root. `CARGO_MANIFEST_DIR` points at `xtask/`, so its parent is
/// the directory holding `contracts/` and `crates/`.
fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives one level below the workspace root")
        .to_path_buf()
}

#[derive(Deserialize)]
struct Inventory {
    fields: Vec<Field>,
}

#[derive(Deserialize)]
struct Field {
    path: String,
    types_by_tool: BTreeMap<String, Vec<String>>,
    presence: BTreeMap<String, f64>,
}

#[derive(Default)]
struct Node {
    /// Segment as it appears in Rust (`r#type` for keywords).
    ident: String,
    /// Full contract path, e.g. `results[].evidence_score`.
    path: String,
    presence: f64,
    types: BTreeSet<String>,
    children: BTreeMap<String, Node>,
}

fn main() -> Result<()> {
    let root_dir = workspace_root();
    let inventory_path = root_dir.join("contracts/fields.json");
    let raw = fs::read_to_string(&inventory_path)
        .with_context(|| format!("read {}", inventory_path.display()))?;
    let inventory: Inventory =
        serde_json::from_str(&raw).with_context(|| "parse contracts/fields.json")?;

    let out_dir = root_dir.join("crates/ferret-core/src/types");
    fs::create_dir_all(&out_dir)?;

    for tool in [
        "search",
        "fetch",
        "extract",
        "crawl",
        "diff",
        "find-similar",
        "cache",
        "watch",
        "research",
        "agent",
    ] {
        let code = generate(&inventory, tool)?;
        // A tool name with a hyphen in it is not a Rust module name.
        let module = tool.replace('-', "_");
        let file = out_dir.join(format!("{module}.rs"));
        fs::write(&file, code)?;
        println!("wrote {}", file.display());
    }

    Ok(())
}

fn generate(inventory: &Inventory, tool: &str) -> Result<String> {
    let mut root = Node {
        ident: String::new(),
        path: String::new(),
        presence: 1.0,
        ..Default::default()
    };

    for field in &inventory.fields {
        let Some(types) = field.types_by_tool.get(tool) else {
            continue;
        };
        let presence = *field.presence.get(tool).unwrap_or(&0.0);
        if presence <= 0.0 {
            continue;
        }
        insert(&mut root, &field.path, presence, types);
    }

    let mut out = String::new();
    writeln!(
        out,
        "//! Generated skeleton — see `cargo run -p xtask --bin gen-types`."
    )?;
    writeln!(out, "//!")?;
    writeln!(
        out,
        "//! Hand-corrected after generation: numeric domains, source-derived"
    )?;
    writeln!(
        out,
        "//! types for paths the capture never populated, and doc comments."
    )?;
    writeln!(
        out,
        "//! Regenerating overwrites this file; do not hand-edit without"
    )?;
    writeln!(out, "//! re-running the generator first.\n")?;
    writeln!(out, "use serde::{{Deserialize, Serialize}};")?;
    writeln!(out, "use schemars::JsonSchema;\n")?;
    writeln!(out, "#[allow(unused_imports)]\nuse crate::enums::*;")?;
    writeln!(out, "#[allow(unused_imports)]")?;
    writeln!(out, "use crate::tristate::TriState;")?;
    writeln!(out, "#[allow(unused_imports)]")?;
    writeln!(out, "use super::handwritten::*;\n")?;

    emit_structs(&mut out, &root, tool)?;
    Ok(out)
}

fn insert(node: &mut Node, path: &str, presence: f64, types: &[String]) {
    if path.is_empty() {
        node.types.extend(types.iter().cloned());
        return;
    }
    let segments: Vec<&str> = path.split('.').collect();
    let mut cur = node;
    let mut walked = String::new();
    for segment in segments {
        let is_array = segment.ends_with("[]");
        let bare = segment.trim_end_matches("[]");
        let key = if is_array {
            format!("{bare}[]")
        } else {
            bare.to_string()
        };
        if !walked.is_empty() {
            walked.push('.');
        }
        walked.push_str(&key);
        let child = cur.children.entry(key.clone()).or_insert_with(|| Node {
            ident: rust_ident(bare),
            path: walked.clone(),
            // A container's own presence is not meaningful: presence is already
            // normalised by the parent's instance count, so every node's number
            // is a fraction of ITS parent. Seeding a container with the pending
            // field's presence made the field compare against itself and look
            // unconditional.
            presence: 1.0,
            ..Default::default()
        });
        if walked == path {
            child.presence = presence;
            child.types.extend(types.iter().cloned());
            return;
        }
        cur = child;
    }
}

fn emit_structs(out: &mut String, node: &Node, tool: &str) -> Result<()> {
    // A subtree behind a union-typed field is not a struct. Checked before recursing,
    // because children are emitted first and would otherwise be written before the
    // parent is pruned: emitting them invents field names from JSON keys
    // (`Chapter 29: Logical Replication` became a Rust identifier) and declares the same
    // struct twice for two different shapes.
    // A path and everything under it: `data[]` is a sibling of `data` in the walker,
    // not a child, so matching the bare path would leave the element structs behind as
    // orphans.
    if PRUNED_SUBTREES
        .iter()
        .any(|(t, p)| *t == tool && (node.path == *p || node.path.starts_with(&format!("{p}["))))
    {
        return Ok(());
    }
    for child in node.children.values() {
        emit_structs(out, child, tool)?;
    }
    if node.children.is_empty() {
        return Ok(());
    }
    if DUPLICATE_STRUCT_PATHS
        .iter()
        .any(|(t, p)| *t == tool && node.path == *p)
    {
        return Ok(());
    }

    let name = struct_name(&node.path, tool)?;
    writeln!(
        out,
        "/// `{}`",
        if node.path.is_empty() {
            "(root)"
        } else {
            &node.path
        }
    )?;
    // No `Default`: a default for `SearchStatus` would be an invented contract
    // value. Callers that need one construct it explicitly.
    writeln!(
        out,
        "#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]"
    )?;
    writeln!(out, "pub struct {name} {{")?;

    // Fields the capture never produced, appended after the captured ones so a
    // reviewer diffing the struct against contracts/fields.md sees the derived fields
    // first and the source-derived ones marked as such.
    for (tool_name, struct_path, field, ty, doc) in EXTRA_FIELDS {
        if *tool_name != tool || *struct_path != node.path {
            continue;
        }
        writeln!(out, "    /// {doc}")?;
        writeln!(
            out,
            "    #[serde(default, skip_serializing_if = \"Option::is_none\")]"
        )?;
        writeln!(out, "    pub {field}: Option<{ty}>,")?;
    }

    for (key, child) in &node.children {
        // A `x[]` child is the element struct of the `x` field, not a field of
        // its own. Emitting both would declare a duplicate.
        if key.ends_with("[]") {
            continue;
        }
        // `child.presence` is already a fraction of the parent's instances, so
        // "conditional" is exactly "not always present" — no parent comparison.
        // The capture's own arithmetic does the normalising; re-deriving it here
        // was the source of two separate miscounts.
        let forced_optional = FORCE_OPTIONAL
            .iter()
            .any(|(t, p)| *t == tool && *p == child.path);
        let conditional = forced_optional || child.presence < 1.0 - 1e-9;
        let nullable = child.types.contains("null");
        let exact = EXACT_TYPES
            .iter()
            .find(|(t, p, _, _)| *t == tool && *p == child.path);
        let base = base_type(child, tool)?;
        let ty = match exact {
            Some((_, _, full, _)) => (*full).to_string(),
            None if conditional || nullable => format!("Option<{base}>"),
            None => base,
        };

        let comment_override = COMMENT_OVERRIDES
            .iter()
            .find(|(t, p, _)| *t == tool && *p == child.path)
            .map(|(_, _, c)| *c);

        // Doc comment first, then attributes — two independent decisions. Nesting
        // the attribute inside the comment branch silently dropped
        // `skip_serializing_if` for every field with a comment override.
        if let Some(c) = comment_override {
            writeln!(out, "    /// {c}")?;
        } else if conditional && forced_optional {
            writeln!(
                out,
                "    /// REQUIRED-BY-CAPTURE, OPTIONAL-BY-SOURCE (see FORCE_OPTIONAL): every \
                 captured run carried it only because none produced `ok`. Absent is valid."
            )?;
        } else if conditional {
            writeln!(
                out,
                "    /// present in {:.0}% of parent instances — conditional: the key is \
                 absent when None",
                child.presence * 100.0
            )?;
        } else if nullable {
            writeln!(
                out,
                "    /// present in {:.0}% of parent instances and nullable — required key, \
                 value may be null",
                child.presence * 100.0
            )?;
        }

        if let Some((_, _, _, skip)) = exact {
            // An override with no skip predicate is a plain type correction — the field is
            // always serialised, so defaulting or skipping it would change the wire.
            if !skip.is_empty() {
                writeln!(
                    out,
                    "    #[serde(default, skip_serializing_if = \"{skip}\")]"
                )?;
            }
        } else if conditional {
            writeln!(
                out,
                "    #[serde(default, skip_serializing_if = \"Option::is_none\")]"
            )?;
        }
        // Nullable-but-required deliberately gets no attribute: the key must be
        // present and may hold null. `default` would silently accept a MISSING
        // key, which is a different wire format.

        let _ = key;
        writeln!(out, "    pub {}: {ty},", child.ident)?;
    }

    writeln!(out, "}}\n")?;
    Ok(())
}

/// Struct names for paths that would otherwise produce unreadable identifiers.
/// Shared names are duplicated per tool module on purpose: the capture showed
/// the same path can hold different types in different tools (`images[]` is
/// `string[]` in fetch and an object array in search).
/// Names for paths that mean different things in different tools.
///
/// The shared table below is keyed by path alone, which is right for `engine_telemetry[]`
/// (one meaning everywhere) and wrong for `results[]`: search's result is a scored web
/// page, find-similar's is a cached document with match signals. Without this table the
/// second one is emitted as `SearchResultItem` inside find-similar's module.
const TOOL_STRUCT_NAMES: &[(&str, &str, &str)] = &[
    ("find-similar", "results[]", "SimilarResult"),
    ("find-similar", "results[].match_signals", "MatchSignals"),
    ("find-similar", "", "FindSimilarOutput"),
    ("research", "", "ResearchOutput"),
    ("research", "sources[]", "ResearchSource"),
    ("research", "citations[]", "ResearchCitation"),
    ("research", "rejected_sources[]", "RejectedSource"),
    ("research", "brief", "ResearchBrief"),
    ("research", "brief.highlights[]", "BriefHighlight"),
    ("research", "brief.highlights[].source_span", "SourceSpan"),
    ("research", "brief.sections", "BriefSections"),
    ("research", "brief.sections.comparison", "BriefComparison"),
    (
        "research",
        "brief.sections.comparison.tradeoffs[]",
        "ComparisonTradeoff",
    ),
    (
        "research",
        "brief.sections.overview.cross_references[]",
        "CrossReference",
    ),
    ("research", "brief.sections.overview", "BriefOverview"),
    (
        "research",
        "brief.sections.overview.cross_references[]",
        "CrossReference",
    ),
    (
        "research",
        "brief.sections.comparison.tradeoffs[]",
        "ComparisonTradeoff",
    ),
    // `agent` reports its own evidence and sources; the shared names would otherwise hand it
    // search's `SearchResultItem` for `sources[]` and the wrong root struct.
    ("agent", "", "AgentOutput"),
    ("agent", "sources[]", "AgentSource"),
    ("agent", "steps[]", "AgentStep"),
    ("agent", "evidence[]", "EvidenceItem"),
    ("agent", "evidence[].source_span", "SourceSpan"),
    ("watch", "", "WatchOutput"),
    ("watch", "jobs[]", "WatchJob"),
    ("watch", "job", "WatchJob"),
    ("watch", "changes_since_last[]", "ChangeReport"),
    ("cache", "", "CacheOutput"),
    ("cache", "results[]", "CacheResultItem"),
    ("cache", "stats", "CacheStats"),
    ("cache", "changes[]", "ChangeReport"),
    ("diff", "", "DiffOutput"),
    ("crawl", "", "CrawlOutput"),
    ("extract", "", "ExtractOutput"),
];

fn struct_name(path: &str, tool: &str) -> Result<String> {
    for (t, p, name) in TOOL_STRUCT_NAMES {
        if *t == tool && *p == path {
            return Ok((*name).to_string());
        }
    }
    let overrides: &[(&str, &str)] = &[
        (
            "",
            match tool {
                "search" => "SearchOutput",
                "fetch" => "FetchOutput",
                "extract" => "ExtractOutput",
                "crawl" => "CrawlOutput",
                "diff" => "DiffOutput",
                "cache" => "CacheOutput",
                "watch" => "WatchOutput",
                "research" => "ResearchOutput",
                "agent" => "AgentOutput",
                other => other,
            },
        ),
        ("results[]", "SearchResultItem"),
        ("results[].evidence_score", "EvidenceScore"),
        ("results[].evidence_score.components", "EvidenceComponents"),
        ("results[].freshness_signal", "FreshnessSignal"),
        ("citations[]", "Citation"),
        ("evidence[]", "EvidenceItem"),
        ("evidence[].source_span", "SourceSpan"),
        ("engine_telemetry[]", "EngineTelemetry"),
        ("engine_warnings[]", "EngineWarning"),
        ("engine_pool", "EnginePool"),
        ("pages[]", "CrawlPage"),
        ("pages[].evidence[]", "CrawlEvidence"),
        ("pages[].evidence[].source_span", "CrawlEvidenceSpan"),
        ("links[]", "CrawlLink"),
        ("hunks[]", "DiffHunk"),
        ("query_understanding", "QueryUnderstanding"),
        ("query_understanding.date_hint", "DateHint"),
        ("brand_collision_warning", "BrandCollisionWarning"),
        // The same three-field object in `fetch` and `crawl`, proven by the capture: the
        // enum values are identical. Unlike `images[]`, which is genuinely two types,
        // naming it the same keeps the module boundary without inventing a synonym.
        ("content_completeness", "ContentCompleteness"),
        // The same object one level down in a crawl page.
        ("pages[].content_completeness", "ContentCompleteness"),
        ("metadata", "PageMetadata"),
    ];
    for (p, n) in overrides {
        if *p == path {
            return Ok((*n).to_string());
        }
    }

    if path.is_empty() {
        bail!("root path for tool {tool} has no override");
    }
    let prefix = match tool {
        "search" => "Search",
        "fetch" => "Fetch",
        "extract" => "Extract",
        "crawl" => "Crawl",
        "diff" => "Diff",
        "find-similar" => "FindSimilar",
        other => other,
    };
    let mut out = String::from(prefix);
    for seg in path.split('.') {
        let seg = seg.trim_end_matches("[]");
        for part in seg.split('_') {
            if part.is_empty() {
                continue;
            }
            let mut chars = part.chars();
            if let Some(first) = chars.next() {
                out.extend(first.to_uppercase());
                out.push_str(chars.as_str());
            }
        }
    }
    Ok(out)
}

/// Corrections that belong in the generator, not in the output file.
///
/// Hand-editing a generated file loses the edit on the next run, so every
/// correction made while reviewing the skeleton lands here instead. Keyed by
/// `(tool, contract path, base Rust type)`; the base type is what gets wrapped in
/// `Option` when the field is conditional or nullable.
///
/// Paths absent from this table fall back to `base_type`'s inference.
const TYPE_OVERRIDES: &[(&str, &str, &str)] = &[
    // `extract.data` is a union of five shapes chosen by the sibling `mode` field:
    // a string, an array of strings, an array of tables, a metadata object, or a
    // structured object. There is no discriminator inside it, so a Rust enum would
    // have to guess and a struct would be wrong for four of the five. The table rows
    // are maps with dynamic keys, so even the one struct-shaped member is not a struct.
    ("extract", "data", "serde_json::Value"),
    ("extract", "mode", "ExtractMode"),
    ("diff", "hunks[].change_type", "DiffChangeType"),
    // Closed value sets (contracts/enums.md).
    ("search", "status", "SearchStatus"),
    ("search", "reason", "SearchStatusReason"),
    ("search", "query_understanding.intent", "Vertical"),
    ("search", "engine_telemetry[].outcome", "EngineOutcome"),
    ("search", "engine_warnings[].code", "EngineWarningCode"),
    ("search", "results[].fetch_failed", "FetchFailedReason"),
    (
        "search",
        "results[].freshness_signal.confidence",
        "FreshnessConfidence",
    ),
    // Empty in every capture, so the walker had no element to type. The reference's own types
    // say what they are; the source wins over the capture, which is the whole reason this table
    // exists.
    ("research", "brief.key_findings", "Vec<String>"),
    ("research", "brief.key_finding_sources", "Vec<i64>"),
    (
        "research",
        "brief.sections.overview.key_findings",
        "Vec<String>",
    ),
    (
        "research",
        "brief.sections.overview.cross_references",
        "Vec<CrossReference>",
    ),
    // A gap is either a country-sized hole (`Limited coverage for: …`) or a named entity no
    // sub-query covered. One capture saw only the first shape; the type has to hold both.
    ("research", "brief.sections.gaps", "Vec<ResearchGap>"),
    (
        "research",
        "rejected_sources[].reason",
        "SourceRejectReason",
    ),
    ("research", "rejected_sources[].stage", "SourceRejectStage"),
    ("research", "brief.query_type", "ResearchQueryType"),
    (
        "research",
        "brief.sections.overview.cross_references[].confidence",
        "ResearchConfidence",
    ),
    ("agent", "steps[].action", "AgentStepAction"),
    ("fetch", "fetch_method", "FetchMethod"),
    ("watch", "jobs[].status", "WatchJobStatus"),
    ("watch", "job.status", "WatchJobStatus"),
    ("fetch", "challenge_class", "ChallengeClass"),
    (
        "crawl",
        "pages[].content_completeness.level",
        "ContentLevel",
    ),
    (
        "crawl",
        "pages[].content_completeness.reason",
        "ContentReason",
    ),
    (
        "crawl",
        "pages[].content_completeness.settled_by",
        "SettledBy",
    ),
    ("fetch", "content_completeness.level", "ContentLevel"),
    ("fetch", "content_completeness.reason", "ContentReason"),
    ("fetch", "content_completeness.settled_by", "SettledBy"),
    // Source-derived: search's `images` is an array of engine hits, while
    // fetch's is an array of asset URLs. The capture never populated search's,
    // so its element type cannot be inferred.
    ("search", "images", "Vec<ImageItem>"),
    ("search", "query_understanding.date_hint", "DateHint"),
    // A float in the reference that the capture only ever saw as `0`.
    (
        "search",
        "results[].evidence_score.components.context_cosine",
        "f64",
    ),
    (
        "search",
        "results[].evidence_score.components.domain_quality",
        "f64",
    ),
];

/// Fields whose Rust type is used verbatim, with no `Option` wrapping.
///
/// Needed for the three-state field: `fetch.solve_method` is ABSENT on a
/// non-challenge failure, PRESENT AND NULL on a blocked challenge, and PRESENT
/// with a method when one cleared it. `Option<Option<T>>` cannot express that in
/// serde — it maps `null` to the outer `None`, collapsing absent into null — so
/// the field uses [`TriState`] and supplies its own attributes.
const EXACT_TYPES: &[(&str, &str, &str, &str)] = &[
    (
        "fetch",
        "solve_method",
        "TriState<SolveMethod>",
        "TriState::is_absent",
    ),
    // Present-and-null in one capture, present-with-a-value in another: the same three-state
    // problem as `solve_method`, and `Option` would collapse "absent" into "null".
    (
        "research",
        "sources[].content_completeness",
        "TriState<crate::types::fetch::ContentCompleteness>",
        "TriState::is_absent",
    ),
    // The capture cannot prove this one and is actively misleading about it: every agent capture
    // went through the keyless path, where the score is the source's `relevance_score` of `1.0`,
    // and `JSON.stringify(1.0)` is `1`. Seven instances of `1` typed the field `integer`. The
    // reference declares `score: number` and its reranked path emits `7.762514114379883`, so the
    // honest type is a float and the capture is what is narrow here, not the wire.
    ("agent", "evidence[].score", "f64", ""),
];

/// Doc-comment overrides for fields whose generic wording would be misleading.
const COMMENT_OVERRIDES: &[(&str, &str, &str)] = &[
    (
        "agent",
        "evidence[].score",
        "the reference's `number`, typed `integer` by seven keyless captures — every one of them \
     scored the fallback's `relevance_score` of `1.0`, and `JSON.stringify(1.0)` is `1`. See \
     EXACT_TYPES: the field is a float, which is what a reranked reference emits",
    ),
    (
        "agent",
        "warning",
        "OPTIONAL-BY-SOURCE: a partial failure the caller can act on — every fetch failing, or \
     a requested `schema` that could not be honoured. Absent when the run went as asked",
    ),
    (
        "cache",
        "changes[].error",
        "OPTIONAL-BY-SOURCE: set when the re-fetch or the comparison failed for this entry; \
     `changed` is then false and says nothing about the page",
    ),
    (
        "cache",
        "changes[].current_hash",
        "OPTIONAL-BY-SOURCE: the hash the store holds for the entry, which is the *previous* \
     body's hash, not the one just fetched",
    ),
    (
        "fetch",
        "solve_method",
        "tri-state — see [`TriState`]: key absent when the failure was not a challenge, \
     `null` when a challenge blocked the page, a method when one cleared it",
    ),
];

/// Paths that are the same type as another path in the same tool.
///
/// `watch` reports one job twice on a single-URL create — as `job` and as `jobs[0]`, the
/// reference's back-compat pair — and it is one `WatchJob` there. Emitting a struct per path
/// declared `WatchJob` twice in one module, and the singleton's fields were narrower only
/// because no captured single-URL create had been checked yet: a presence statistic dressed up
/// as a type. The richest node wins, which is the array element.
const DUPLICATE_STRUCT_PATHS: &[(&str, &str)] = &[
    ("watch", "job"),
    // Research reports a span twice — in a highlight and in an evidence item — and it is one
    // shape. The first path wins; the second field points at the same struct.
    ("research", "evidence[].source_span"),
];

/// Paths whose subtree must not become structs, because the field is a union.
const PRUNED_SUBTREES: &[(&str, &str)] = &[
    ("extract", "data"),
    // `research.sources[].content_completeness` is the fetch tier's type, used verbatim, so the
    // walker's own struct for that subtree is an orphan with a name synthesised from its path.
    ("research", "sources[].content_completeness"),
];

/// Fields the capture never saw, but the reference's source emits.
///
/// `(tool, struct path, field, rust type, doc)`. A cache hit is the one path the
/// capture could not reach: the reference's one-shot CLI never opens its database
/// (divergence D-4), so `cached` was always `false` and `cached_at` never appeared at
/// all. Now that the port can actually hit its cache, the field has to exist or a
/// served page would silently lose the time it was captured.
///
/// Emitted as optional, because they are absent on every non-cached response — which
/// the capture proves, since it contains no counter-example.
const EXTRA_FIELDS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "watch",
        "jobs[]",
        "selector",
        "String",
        "source-derived, never captured: the CSS selector the caller scoped the watch to. \
         Persisted for forward compatibility; the diff it would scope is not implemented",
    ),
    (
        "watch",
        "changes_since_last[]",
        "previous_hash",
        "String",
        "source-derived, never captured: the hash the job held before this check. Present only \
         when `changed` is true, and never captured because no captured check found a change",
    ),
    (
        "watch",
        "changes_since_last[]",
        "diff_summary",
        "String",
        "source-derived, never captured: a line count of the new body. A watch keeps no old \
         bodies, so this is a count of one side — the reference's own comment calls it an \
         approximation",
    ),
    (
        "watch",
        "changes_since_last[]",
        "error",
        "String",
        "source-derived, never captured: set when the check could not run. `changed` is then \
         false and says nothing about the page",
    ),
    (
        "cache",
        "changes[]",
        "previous_hash",
        "String",
        "source-derived, never captured: the hash of the body the store held before the \
         re-fetch. Present only when `changed` is true",
    ),
    (
        "cache",
        "changes[]",
        "diff_summary",
        "String",
        "source-derived, never captured: a one-line count of what changed, in lines — \
         `N lines added, N lines removed, N lines modified`",
    ),
    (
        "cache",
        "",
        "cleared",
        "i64",
        "source-derived, never captured: how many rows a filtered `clear` removed. No capture \
         performed a destructive clear against the baseline store, so the field is documented \
         from the source rather than observed",
    ),
    (
        "fetch",
        "",
        "cached_at",
        "String",
        "source-derived, never captured: the capture time of a served cache row \
         (`YYYY-MM-DD HH:MM:SS`, UTC). Absent unless `fetch_method` is `cache`",
    ),
    (
        "search",
        "results[]",
        "image_url",
        "String",
        "source-derived, never captured: the binary asset URL on an image result. Its \
         presence is what makes a result an image result",
    ),
    (
        "search",
        "results[]",
        "image_alt",
        "String",
        "source-derived, never captured: alt text for the asset, when the engine gives one",
    ),
    (
        "search",
        "results[]",
        "thumbnail_url",
        "String",
        "source-derived, never captured: a preview-sized copy of an image result's asset",
    ),
    (
        "search",
        "results[]",
        "width",
        "u32",
        "source-derived, never captured: pixel width, present only together with `height`",
    ),
    (
        "search",
        "results[]",
        "height",
        "u32",
        "source-derived, never captured: pixel height, present only together with `width`",
    ),
    (
        "search",
        "results[]",
        "cached_at",
        "String",
        "source-derived, never captured: the time the stored answer was captured. \
         Absent unless this result came from storage",
    ),
];

/// Fields the capture cannot prove optional, but the reference source does.
///
/// Every captured response carried a `reason`, because no run produced
/// `status: ok` — the reference emits `reason` only alongside `partial`,
/// `empty` or `failed`. Leaving it required would make the port reject a
/// perfectly valid `ok` response, so the source wins over the capture and the
/// field is recorded as source-derived.
const FORCE_OPTIONAL: &[(&str, &str)] = &[
    ("search", "reason"),
    // The captures only ever reached `check_changes` through the CLI, which calls the tool
    // without a router, so every entry carried `error` and `current_hash` and neither
    // `previous_hash` nor `diff_summary` ever appeared. The reference's own `ChangeReport`
    // declares both of those optional; the source wins over the capture.
    ("cache", "changes[].error"),
    ("cache", "changes[].current_hash"),
    // Same type, same reasoning: a check that found a change has no `current_hash` absence,
    // but a check that failed has no hash at all.
    ("watch", "changes_since_last[].current_hash"),
    // The two refusal captures carry no `brief` at all: a refused call has nothing to brief.
    ("research", "brief"),
    // Only a comparison question produces one, and only two captures were comparisons.
    ("research", "brief.sections.comparison"),
    // Absent when no candidate was rejected, which is the common case.
    ("research", "rejected_sources"),
    // The capture's only fts5-bearing rows all came from the cache leg, so the field looks
    // required. A search-only result has no cache rank, and the reference's type says
    // `fts5_rank?: number`.
    ("find-similar", "results[].match_signals.fts5_rank"),
    // The reference's `CrawlResultItem` declares `evidence?: EvidenceItem[]`; every
    // captured run carried it only because the reference always builds it. This port does
    // not build per-page evidence yet, so the field is absent and says so by being absent.
    ("crawl", "pages[].evidence"),
];

fn base_type(node: &Node, tool: &str) -> Result<String> {
    for (t, path, rust) in TYPE_OVERRIDES {
        if *t == tool && *path == node.path {
            return Ok((*rust).to_string());
        }
    }

    let t = &node.types;

    if t.contains("null") && t.len() == 1 {
        // Declared nullable but never populated in this capture. The reference
        // source names the type; the generator cannot see it, so the caller
        // gets a permissive placeholder to correct by hand.
        return Ok("serde_json::Value".into());
    }

    if t.contains("array") {
        // Element kind lives on the key path. `object` means there is a sibling
        // `<path>[]` node holding the element struct.
        if t.contains("object") {
            let elem_path = format!("{}[]", node.path);
            return Ok(format!("Vec<{}>", struct_name(&elem_path, tool)?));
        }
        if t.contains("string") {
            return Ok("Vec<String>".into());
        }
        if t.contains("number") {
            return Ok("Vec<f64>".into());
        }
        if t.contains("integer") {
            return Ok(format!("Vec<{}>", integer_type(&node.ident)));
        }
        if t.contains("boolean") {
            return Ok("Vec<bool>".into());
        }
        // `array` alone: always empty in the capture, so no element type was
        // recorded. A gap in the fixture set, not a type decision.
        return Ok("Vec<serde_json::Value>".into());
    }

    if t.contains("object") {
        return struct_name(&node.path, tool);
    }

    // Scalars. A set of {integer, number} means the capture saw both; f64
    // accepts either on the wire, i64 does not.
    if t.contains("number") {
        return Ok("f64".into());
    }
    if t.contains("boolean") {
        return Ok("bool".into());
    }
    if t.contains("integer") {
        return Ok(integer_type(&node.ident).into());
    }
    if t.contains("string") {
        return Ok("String".into());
    }
    Ok("serde_json::Value".into())
}

/// Observed numeric domain → Rust integer type. `u64` everywhere would work,
/// but a negative `http_status` or a negative latency should be unrepresentable.
fn integer_type(field: &str) -> &'static str {
    let name = field.trim_start_matches("r#");
    match name {
        "http_status" => "u16",
        "index" | "engine_consensus" | "healthy" | "total" | "result_count" | "dedup_kept" => "u32",
        _ if name.ends_with("_ms") => "u64",
        "start" | "end" => "u64",
        _ => "i64",
    }
}

/// Rust keywords that can appear as JSON field names.
fn rust_ident(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "type", "match", "box", "move", "ref", "as", "use", "in", "fn", "impl", "mod", "self",
        "where", "trait", "enum", "struct", "let", "const", "static", "loop", "for", "while", "if",
        "else", "return", "break", "continue", "true", "false", "async", "await", "dyn", "final",
        "override", "priv", "unsafe", "extern", "crate", "super",
    ];
    if KEYWORDS.contains(&name) {
        format!("r#{name}")
    } else {
        name.replace('-', "_")
    }
}
