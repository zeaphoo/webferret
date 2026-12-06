## Context

See `proposal.md` — Why. The constraint that shapes everything here: the wire
format is already fixed by `contracts/`, which is generated from 71 real calls
against the reference binary. This change has no freedom to design a nicer
format; it has to reproduce an existing one precisely, and prove it.

Three facts from the capture drive the design and are easy to get wrong:

1. A failure has **two different shapes** depending on surface. The CLI returns
   the tool's own output object with a prose `error`; MCP returns a stage
   envelope `{error, error_reason, stage}` where `error` is a machine code.
   Both are contract (see `specs/core/response-contract`).
2. Field presence is **conditional**, not optional-by-convenience. 48 of the 107
   captured paths appear in fewer than 100% of runs, and the condition is a real
   behavioral trigger (rerank ran, evidence existed, page was blocked).
3. The reference has a **real defect**: page bodies are never cached on `search`
   because the content-fetch stage outlives database shutdown in the one-shot
   CLI path. Reproducing it faithfully would mean reproducing a bug.

## Goals / Non-Goals

**Goals**

- A `ferret-core` crate whose types *are* the contract: `serde` for the wire,
  `schemars` for the MCP tool schemas, so one definition serves both.
- A shape-parity check that fails the build on any drift, runs offline, and
  names the golden file that proves a field is required.
- Make the two failure shapes and the three payload projections impossible to
  confuse, by putting them behind distinct types rather than a flag.

**Non-Goals**

- Any tool implementation, engine adapter, or transport. Those are `m0` upward.
- A ranking threshold. This environment cannot produce the evidence for one.
- A general-purpose schema-generation framework. Two projections and ten tools
  do not justify abstraction beyond a small helper.

## Decisions

### D1. Types derive serialization and schema from one definition

`serde` for the wire and `schemars` for the MCP tool input/output schemas, on the
same structs. The reference hand-writes 590 lines of JSON Schema
(`src/server/tool-schemas.ts`) alongside separate TypeScript interfaces, and the
two drift silently. Deriving both removes that class of defect.

*Alternative rejected:* keep schemas hand-written for control. The control is
worth nothing here — the format is not ours to design.

### D2. Conditional fields are `Option<T>` with an explicit presence condition

Rust cannot express "present when the reranker ran" in the type system, so the
condition lives in a named predicate next to the field and in the spec scenario
that pins it:

```rust
pub struct EvidenceComponents {
    pub base_rrf: f64,
    pub domain_quality: f64,
    pub lexical_alignment: f64,
    pub engine_consensus: u32,
    pub rare_terms: f64,
    /// Present exactly when the cross-encoder reranker ran. See
    /// specs/core/response-contract, "Result enriched with a cross-encoder score".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cross_encoder: Option<f32>,
}
```

`skip_serializing_if` rather than serializing `null`, because the capture shows
the key **absent**, not null. A `null` would be a different wire format.

*Alternative rejected:* a builder that enforces presence at construction. It adds
machinery for a condition the parity check already verifies against real data.

### D3. Two failure shapes, two types, one conversion point

```rust
// The internal failure every tool produces.
pub struct ToolError { pub code: ErrorCode, pub reason: String, pub stage: Stage, pub hint: Option<String> }

// What MCP renders: the stage envelope, error = machine code.
pub struct StageEnvelope { pub error: ErrorCode, pub error_reason: String, pub stage: Stage, pub hint: Option<String> }

// What the CLI renders: the tool's own output shape, error = prose.
pub struct CliFailure<'a, T> { #[serde(flatten)] pub payload: &'a T, pub error: String, /* ... */ }
```

The conversion happens once, in the surface adapter (`ferret-cli` / `ferret-mcp`),
never inside `ferret-core`. That way "which shape is this" is answered by the
type, not by remembering which caller you are.

`ErrorCode` is a closed enum, `stage` is a closed enum. Prose lives in `reason`
and is free-form; the code is the contract.

### D4. Strict deserialization — no `#[serde(flatten)] extra` catch-all

Tempting to add a `flatten` map so unknown fields never break the port. Rejected
for the parity phase: a catch-all silently absorbs exactly the drift this change
exists to catch. A field the reference starts emitting must be a build failure,
not a silent passthrough.

Once `m5` is reached and the format is stable, a `deny_unknown_fields` relaxation
can be revisited as its own change with its own spec delta.

### D5. The shape check is a round-trip against golden, not a schema comparison

For each golden file:

1. Deserialize into the Rust type. A failure is a type defect.
2. Re-serialize and compare to the original **as a normalized JSON tree**
   (object key order ignored, array order preserved).
3. Assert the presence conditions: for every path the capture marks as
   conditional, the Rust output's presence matches the golden's presence.

Step 2 is what catches a field the Rust type drops or renames. Step 3 is what
catches a field the Rust type makes always-present when it should be conditional.

*Alternative rejected:* compare against `contracts/fields.json` only. That checks
the type has *a* field of that name, not that it serializes identically — a
renamed field with the same type would pass.

### D6. Number types follow the observed domain, not `i64` everywhere

`total_time_ms`/`*_ms` → `u64`. `http_status` → `u16`. `relevance_score`,
`evidence_score.*` → `f64` (the capture shows integers deserializing as numbers,
e.g. `final: 1` — `f64` accepts both, `i64` would not). `engine_consensus` →
`u32`. `source_span` offsets → `u64`.

Consequence worth stating: a `f64` that arrives as `1` re-serializes as `1.0`.
The round-trip comparison in D5 normalizes numeric equality, not numeric
formatting, or every integer-valued float would be a false failure.

### D7. The cache schema is copied, not designed

Table and column names come from `src/cache/migrations/` verbatim; the file is
`cache.db`. The Rust side accesses it through a single-threaded actor
(`mpsc` + `oneshot` reply) rather than `spawn_blocking` per query, because
`rusqlite` is synchronous and per-query blocking-pool dispatch adds jitter with
no benefit at this concurrency.

This change only *declares* the constraint and creates the migration file copies;
the actor itself lands in `m1`.

### D8. Divergences are data, not comments

Three are known today. They live in `openspec/changes/establish-contracts/divergences.md`
and each gets a parity-check exemption with a reason string, so the check reports
"known divergence: <reason>" rather than failing:

| divergence | reference | port | why |
|---|---|---|---|
| Page bodies on `search` | never cached (`Database not initialized`) | cached normally | the reference behavior is a shutdown race, not a design |
| Missing browser tier | auto-installs mid-request, hangs past 120s | fails fast with `browser_unavailable` | installing a 175 MB component inside a tool call is not a contract |
| `warning` / `notice` | surface-dependent rename | same rename, but from one typed payload | keeps the rename visible in one place instead of two |

## Risks / Trade-offs

**Divergence risk: the capture, not the reference source, becomes the truth.**
The capture is 71 calls; the reference has more code paths than it exercised.
→ Mitigation: every new fixture that exposes a previously unseen shape becomes a
new golden entry, and the contract is regenerated. Treat a coverage gap as a
fixture to add, never as a reason to hand-edit types.

**Over-fitting to one environment.** `fetch_method` `tls-impersonation` and
`reddit-api` appear 0 times in the capture; they are in the spec from the
reference's source, not from observation. If they are wrong the port will not
know until those paths are exercised.
→ Mitigation: mark unexercised enum variants in code with a comment naming them
as source-derived, and add fixtures for them as soon as the tier is available.

**Round-trip comparison is fragile to numeric formatting.**
→ Mitigation: D6 normalization, plus a golden-derived expected-value table rather
than string comparison of the serialized bytes.

**`schemars` 1.x vs the version `rmcp` re-exports can mismatch.**
→ Mitigation: pin `schemars` to whatever `rmcp` depends on, in the workspace
`[workspace.dependencies]`, and let `cargo` unify. Verified before `m0`.

**The contract is frozen before the format is fully understood.** A field that
exists but was never triggered in 71 calls will be missing from the types.
→ Mitigation: `m0` onward deserializes reference output in degradation-parity
runs; an unknown field surfaces there. Until then, accept the gap explicitly.

## Migration Plan

Greenfield: no migration, no rollback beyond `git revert`.

Order of work is fixed by the dependency between artifacts:

1. `crates/ferret-core` with types derived from `contracts/fields.json`
2. `xtask/parity` shape check over `parity/golden/**`
3. Divergence register + check exemptions
4. Only then does `m0` start, because `m0`'s MCP schemas come from these types

Rollback is per-commit; there is no persisted state until `m1`.

## Open Questions

- Which `schemars` major version `rmcp` 3.12 pins. Answerable by reading the
  lockfile at `m0` time; it does not change any decision here.
- Whether the reference's `stage` enum has values beyond the ten observed in
  tool handlers. Deferred until a fixture triggers one; the enum is
  `#[non_exhaustive]` so adding one is not a breaking change.

---

## Adjustments made during apply

Recorded because these decisions changed after the plan was written, and a plan
that silently disagrees with the code is worse than no plan.

### A1. D3 dropped its `CliFailure` wrapper

The plan proposed a `CliFailure<T>` newtype that flattened the payload and added
a prose `error`. Implementing it revealed there is nothing to wrap: the CLI has no
envelope, so a failed `webferret fetch` simply **is** a `FetchOutput` with `error`
populated and an empty body. A newtype would have invented a distinction the wire
does not carry, and would have collided with `FetchOutput`'s own `http_status`
when flattened.

What survives is the part that mattered: `ErrorCode` (machine) and
`ToolError::reason` (prose) are different types, and `StageEnvelope` is the only
projection that pairs a code with a stage.

### A2. Presence had to be instance-based, not run-based

The first derivation computed presence per run. That made `results` look
conditional at 59%, because 41% of runs legitimately returned zero results — a
generated `Option<Vec<_>>` that would have broken every successful search. Three
separate miscounts had to be fixed before the number meant anything:

1. run-based denominator → instance-based;
2. object array elements counted twice, producing a suspiciously exact 50% on
   every element field;
3. the array's own path reported as a field, so `engine_pool.reasons[]` read as
   100% when 4 of 41 runs omitted the key.

The final model: `presence(path) = instances holding the key / instances of the
parent`, with a zero denominator meaning "no evidence" and reported as 100%. With
that, `conditional` is simply `presence < 1.0` — the earlier parent-relative
comparison was compensating for the broken denominator and is gone.

### A3. `Option<Option<T>>` cannot model a three-state field

`solve_method` is absent on a non-challenge failure, `null` on a blocked
challenge, and a method when one cleared it. serde's `Deserialize` for
`Option<Option<T>>` maps JSON `null` to the *outer* `None`, so `Some(None)` is
unreachable from the wire and the two states collapse. Added `TriState<T>` with a
hand-written `Deserialize` (absent comes from `#[serde(default)]`, `null` becomes
`Present(None)`) and a `Serialize` that refuses to write `Absent` at all, so a
missing `skip_serializing_if` is an error rather than a silent `null`.

This is D9 in the README. It is the only field in the contract that needs it.

### A4. Two packages, not one

`gen-types` initially lived in `xtask` alongside the parity check, which made
`xtask` depend on `ferret-core`. The first regeneration deadlocked: the generated
file did not compile, so `cargo run -p xtask --bin gen-types` could not build the
generator that would have fixed it. `xtask` now has no `ferret-core` dependency and
the check lives in `crates/ferret-parity`.

### A5. Two contract bugs the codegen found before any Rust was written

Worth noting because they validate the "derive, then generate" order:

- `types` was merged across tools, so `images[]` reported `array | string` — true
  of fetch, false of search. Per-tool type sets are now part of the contract.
- `engine_warnings[].engine`, `metadata.og_type` and `metadata.language` all
  passed the closed-set heuristic while being open sets (plugin engines, Open
  Graph types, BCP-47 tags). They are now excluded explicitly in the derivation,
  with the reason recorded, so `enums.md` only lists types the Rust side owes.

### A6. `reason` is optional by source, not by capture

No captured run produced `status: ok`, so every response carried a `reason` and
the capture calls it required. The reference emits it only alongside `partial`,
`empty` or `failed`, so the field is in `FORCE_OPTIONAL` with a comment saying the
capture was insufficient. This is the general shape of a source-derived
correction: the capture wins on values, the source wins on coverage.
