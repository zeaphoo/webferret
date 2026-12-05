#!/usr/bin/env node
/**
 * Derive the response contract from captured golden output.
 *
 * Walks every captured reference result, collects the union of field paths with
 * their types, presence rates and observed value sets, then emits:
 *
 *   contracts/fields.json   machine-readable inventory (input for codegen)
 *   contracts/fields.md     human-readable table, grouped by tool
 *   contracts/enums.md      fields whose observed values form a closed set
 *   contracts/report.md     capture statistics + findings
 *
 * # The presence model
 *
 * Presence is **instance-based, not run-based**, and this distinction is
 * load-bearing:
 *
 *   presence(path) = instances where the key exists / instances of the parent
 *
 * A run-based ratio cannot tell "this key is absent" from "this array was empty".
 * Counting per run made `results` look conditional (59%) when it is in fact
 * always present and merely empty on zero-result runs — which would have made the
 * Rust type `Option<Vec<_>>` and broken every successful search.
 *
 * With an instance denominator, an array that is always empty yields a zero
 * denominator and therefore presence 1.0: no evidence of conditionality. Element
 * fields are measured only over elements that actually exist.
 *
 * Usage: node parity/derive-contract.mjs [--check]
 */

import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { isDeepStrictEqual } from 'node:util';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(HERE, '..');
const CONTRACTS = join(ROOT, 'contracts');

/**
 * `--check` regenerates into a scratch directory and diffs against `contracts/`
 * instead of writing. This is the guard that keeps the contract honest: a file
 * edited by hand stops matching what the derivation produces, and the build says
 * so rather than the drift being discovered months later.
 */
const CHECK = process.argv.includes('--check');
const OUT = CHECK ? mkdtempSync(join(tmpdir(), 'ferret-contract-')) : CONTRACTS;

const TOOLS = ['search', 'fetch', 'extract', 'crawl', 'diff', 'find-similar', 'cache', 'watch', 'research', 'agent'];

// ---------------------------------------------------------------- walk

const NULL = 'null';

function typeOf(v) {
  if (v === null) return NULL;
  if (Array.isArray(v)) return 'array';
  if (Number.isInteger(v)) return 'integer';
  if (typeof v === 'number') return 'number';
  return typeof v; // string | boolean | object
}

function truncate(s, n = 90) {
  const flat = String(s).replace(/\s+/g, ' ').trim();
  return flat.length > n ? `${flat.slice(0, n - 1)}…` : flat;
}

/**
 * Per-tool accumulator.
 *
 * `instances` counts how many times a container at a path existed (root = once
 * per run, `results[]` = once per element). `present` counts how many of those
 * had the child key. `types` is the per-tool type set for the path.
 */
function newAcc() {
  return { instances: new Map(), present: new Map(), types: new Map(), samples: new Map(), distinct: new Map(), overflow: new Set() };
}

function bump(map, key, by = 1) {
  map.set(key, (map.get(key) ?? 0) + by);
}

function addType(acc, path, type) {
  let s = acc.types.get(path);
  if (!s) {
    s = new Set();
    acc.types.set(path, s);
  }
  s.add(type);
}

function addSample(acc, path, sample) {
  const text = String(sample);
  let s = acc.samples.get(path);
  if (!s) {
    s = new Set();
    acc.samples.set(path, s);
  }
  if (s.size < 4) s.add(text);

  if (acc.overflow.has(path)) return;
  let d = acc.distinct.get(path);
  if (!d) {
    d = new Set();
    acc.distinct.set(path, d);
  }
  d.add(text);
  if (d.size > 32) {
    acc.overflow.add(path);
    d.clear();
  }
}

function joinPath(prefix, key) {
  return prefix ? `${prefix}.${key}` : key;
}

/**
 * Visit one object instance, counting keys against its own instance count.
 *
 * Bumps `present` for the path as well as `instances`: for an array-element path
 * the element's "presence" is its existence, and its children divide by the same
 * number. Bumping only `instances` here left element paths dividing by twice the
 * element count when the caller had already counted the element, which showed up
 * as a suspiciously exact 50% presence on every element field.
 */
function visitObject(acc, obj, prefix) {
  bump(acc.instances, prefix);
  bump(acc.present, prefix);
  for (const [key, value] of Object.entries(obj)) {
    const keyPath = joinPath(prefix, key);
    bump(acc.present, keyPath);

    if (Array.isArray(value)) {
      // The array's element kind is recorded on the KEY path, not on a separate
      // `key[]` row. A `key[]` row would carry a presence computed against the
      // wrong denominator and read as a field in its own right, which is how
      // `engine_pool.reasons[]` ended up reported at 100% when 4 of 41 runs
      // omitted the key entirely. `key[]` survives only as the denominator for
      // element fields.
      const elemPath = `${keyPath}[]`;
      addType(acc, keyPath, 'array');
      for (const item of value) {
        if (item !== null && typeof item === 'object' && !Array.isArray(item)) {
          addType(acc, keyPath, 'object');
          visitObject(acc, item, elemPath);
        } else {
          bump(acc.instances, elemPath);
          bump(acc.present, elemPath);
          const t = typeOf(item);
          addType(acc, keyPath, t);
          addSample(acc, keyPath, item);
        }
      }
      continue;
    }

    if (value !== null && typeof value === 'object') {
      addType(acc, keyPath, 'object');
      visitObject(acc, value, keyPath);
      continue;
    }

    const t = typeOf(value);
    addType(acc, keyPath, t);
    addSample(acc, keyPath, value === null ? 'null' : truncate(value));
  }
}

/**
 * Presence of `path` among instances of its parent.
 *
 * Parent of `a.b` is `a`; parent of `a[]` is `a`; parent of `a[].b` is `a[]`.
 * Returns 1.0 when the parent never existed — no denominator, no evidence of
 * conditionality, so the field is treated as always present.
 */
function presenceOf(acc, path) {
  const parent = parentPath(path);
  const denom = acc.instances.get(parent) ?? 0;
  if (denom === 0) return 1.0;
  const num = acc.present.get(path) ?? 0;
  return Math.min(1, num / denom);
}

function parentPath(path) {
  // Element fields (`results[].title`) divide by the element instances
  // (`results[]`), which is exactly the parent segment. Key fields
  // (`results`, `engine_pool.reasons`) divide by their containing object. Both
  // are "drop the last segment" — the array marker rides along on the segment.
  const segs = path.split('.');
  segs.pop();
  return segs.join('.');
}

// ---------------------------------------------------------------- load

function loadGolden(tool) {
  const dir = join(HERE, 'golden', tool);
  if (!existsSync(dir)) return [];
  const out = [];
  for (const f of readdirSync(dir).filter((f) => f.endsWith('.json')).sort()) {
    const rec = JSON.parse(readFileSync(join(dir, f), 'utf8'));
    out.push({ id: rec.meta.id, meta: rec.meta, result: rec.result });
  }
  return out;
}

/**
 * Refuse to derive a contract from an incomplete capture set.
 *
 * Found the hard way while adding `research`: the fixtures listed eight questions, five had been
 * captured, and the inventory described `brief.sections.comparison` as absent entirely and
 * `sources[].content_completeness` as missing. The generated types were narrower than the wire and
 * nothing said so. A capture directory holding fewer results than its fixture file lists is a
 * half-finished run, not an input.
 */
function assertCaptureComplete(tools) {
  const fixtureKey = {
    search: 'queries',
    fetch: 'urls',
    extract: 'extracts',
    crawl: 'crawls',
    diff: 'diffs',
    'find-similar': 'similars',
    cache: 'caches',
    watch: 'watches',
    research: 'researches',
    agent: 'agents',
  };
  const missing = [];
  for (const tool of tools) {
    const key = fixtureKey[tool];
    const fixtures = JSON.parse(readFileSync(join(HERE, 'fixtures', `${key}.json`), 'utf8'));
    for (const item of fixtures[key] ?? []) {
      if (!existsSync(join(HERE, 'golden', tool, `${item.id}.json`))) {
        missing.push(`${tool}/${item.id}`);
      }
    }
  }
  if (missing.length > 0) {
    console.error(`refusing to derive a contract: ${missing.length} fixture(s) not captured`);
    for (const id of missing.slice(0, 20)) console.error(`  ${id}`);
    console.error('capture them first: node parity/capture.mjs --tool <tool>');
    process.exit(1);
  }
}

// ---------------------------------------------------------------- analyze

const toolRuns = {};
assertCaptureComplete(TOOLS);

const accs = {};

for (const tool of TOOLS) {
  const runs = loadGolden(tool);
  toolRuns[tool] = runs;
  const acc = newAcc();
  accs[tool] = acc;
  for (const run of runs) {
    if (run.result === null || run.result === undefined) continue;
    if (Array.isArray(run.result) || typeof run.result !== 'object') continue;
    visitObject(acc, run.result, '');
  }
}

// Union of paths across tools, with per-tool type sets and presence.
const allPaths = new Set();
for (const tool of TOOLS) {
  for (const p of accs[tool].present.keys()) allPaths.add(p);
  for (const p of accs[tool].types.keys()) allPaths.add(p);
}
allPaths.delete('');

// A bare `x[]` path is a denominator, not a field: its element kind lives on the
// key path. Emitting it would double-report every array.
const rows = [...allPaths].filter((p) => !p.endsWith('[]')).sort().map((path) => {
  const typesByTool = {};
  const presence = {};
  const samples = new Set();
  const samplesByTool = {};
  for (const tool of TOOLS) {
    const acc = accs[tool];
    if (!acc.present.has(path) && !acc.types.has(path)) continue;
    typesByTool[tool] = [...(acc.types.get(path) ?? [])].sort();
    presence[tool] = presenceOf(acc, path);
    samplesByTool[tool] = [...(acc.samples.get(path) ?? [])].slice(0, 4);
    for (const s of acc.samples.get(path) ?? []) samples.add(s);
  }
  return {
    path,
    types: [...new Set(Object.values(typesByTool).flat())].sort(),
    types_by_tool: typesByTool,
    presence,
    // Per tool as well as unioned. Unioned alone was misleading: `agent`'s `warning` sample was
    // "all engines failed or no results", which is `search`'s sentence. A sample is evidence for
    // the type beside it, and evidence from a different tool is not evidence.
    samples_by_tool: samplesByTool,
    samples: [...samples].slice(0, 4),
  };
});

// ---------------------------------------------------------------- enums

// A value that looks like a tag rather than prose: no whitespace, bounded
// length, identifier-ish characters. Free-text fields can accidentally have few
// distinct values in a small capture, so the shape check separates a real closed
// set from a coincidence.
const TAG_RE = /^[A-Za-z0-9_.:-]{1,40}$/;

/**
 * Paths that pass the shape test but are open sets, not closed ones. Listing them
 * explicitly is the point: "we looked and decided this is not an enum" is a
 * decision worth recording, and it keeps `enums.md` actionable — every row in it
 * is a type the Rust side is expected to define.
 */
const OPEN_SET_PATHS = new Set([
  // Engine identifiers. Plugins can register arbitrary engines, so the set is
  // open by construction.
  'engine_warnings[].engine',
  // Open Graph protocol values.
  'metadata.og_type',
  // BCP-47 language tags, plus whatever a page mislabels itself as.
  'metadata.language',
  // A content hash, truncated to twelve hex characters. Five captures produced five
  // distinct values and no repeats, which is exactly what a small sample of an open set
  // looks like — the heuristic cannot tell it from a tag vocabulary, so a person does.
  'pages[].evidence[].citation_id',
  'evidence[].citation_id',
]);

const enums = [];
for (const tool of TOOLS) {
  const acc = accs[tool];
  for (const [path, types] of acc.types) {
    if (acc.overflow.has(path)) continue;
    if (OPEN_SET_PATHS.has(path)) continue;
    // Strings only. A numeric "closed set" is almost always a data range.
    if (types.size !== 1 || !types.has('string')) continue;
    const distinct = [...(acc.distinct.get(path) ?? [])];
    const occurrences = acc.present.get(path) ?? 0;
    if (occurrences < 3) continue;
    if (distinct.length < 2 || distinct.length > 12 || distinct.length >= occurrences) continue;
    if (!distinct.every((v) => TAG_RE.test(v))) continue;
    enums.push({ tool, path, values: distinct, count: occurrences });
  }
}
enums.sort((a, b) => a.path.localeCompare(b.path) || a.tool.localeCompare(b.tool));

// ---------------------------------------------------------------- emit

mkdirSync(OUT, { recursive: true });

const jsonOut = {
  generated_at: CHECK ? 'normalised' : new Date().toISOString(),
  source: `reference capture (${toolRuns.search[0]?.meta.wigolo_version ?? '?'})`,
  presence_model:
    'instance-based: presence = instances where the key exists / instances of the parent. ' +
    'A zero denominator yields 1.0 (always present).',
  tools: Object.fromEntries(
    TOOLS.map((t) => [t, {
      runs: toolRuns[t].length,
      parsed: toolRuns[t].filter((r) => r.result != null).length,
    }]),
  ),
  fields: rows.map((r) => ({ ...r, occurrences: accs.search.types.get(r.path) ? 1 : 1 })),
  enums,
};
for (const f of jsonOut.fields) delete f.occurrences;
writeFileSync(join(OUT, 'fields.json'), JSON.stringify(jsonOut, null, 2));

// ---- fields.md

function renderFields(tool) {
  const toolRows = rows.filter((r) => r.types_by_tool[tool]);
  const lines = [
    `### ${tool}`,
    '',
    `Captured runs: ${toolRuns[tool].length}. Presence is measured against the`,
    "parent's instance count, not against the run count — see the model note at the",
    'top of this file.',
    '',
    '| path | type | presence | sample |',
    '|---|---|---|---|',
  ];
  for (const r of toolRows) {
    const presence = ((r.presence[tool] ?? 0) * 100).toFixed(0);
    const sample = (r.samples_by_tool?.[tool]?.[0] ?? r.samples[0] ?? '').replace(/\|/g, '\\|');
    lines.push(`| \`${r.path}\` | ${r.types_by_tool[tool].join(' \\| ')} | ${presence}% | ${sample} |`);
  }
  return lines.join('\n');
}

const fieldsMd = [
  '# Response contract — derived from golden capture',
  '',
  '> Generated by `parity/derive-contract.mjs`. Do not edit by hand.',
  '>',
  '> Presence is instance-based: `presence(path) = instances where the key exists /',
  '> instances of the parent`. A field at 100% is a contract obligation; below 100%',
  '> it is conditional and the Rust type must be `Option<T>` with the same',
  '> condition. A zero denominator means no evidence either way and is reported as',
  '> 100%.',
  '',
  '## Type mapping used by this table',
  '',
  '| captured | Rust |',
  '|---|---|',
  '| `string` | `String` |',
  '| `integer` | `u64` / `u32` / `u16` by observed domain |',
  '| `number` | `f64` |',
  '| `integer` + `number` | `f64` — one type must accept both on the wire |',
  '| `boolean` | `bool` |',
  '| `null` | nullable: `Option<T>`, key present, value `null` |',
  '| `array` + `string` | `Vec<String>` |',
  '| `array` + `object` | `Vec<Struct>` |',
  '| `array` alone | element type unknown — array was always empty |',
  '',
  ...TOOLS.map(renderFields),
].join('\n');
writeFileSync(join(OUT, 'fields.md'), fieldsMd);

// ---- enums.md

const enumsMd = [
  '# Closed value sets — derived from golden capture',
  '',
  '> Generated by `parity/derive-contract.mjs`. These become Rust enums with',
  '> `#[serde(rename_all = "snake_case")]`, not `String`.',
  '',
  '| tool | path | observed values | occurrences |',
  '|---|---|---|---|',
  ...enums.map((e) => `| ${e.tool} | \`${e.path}\` | ${e.values.map((v) => `\`${v}\``).join(', ')} | ${e.count} |`),
].join('\n');
writeFileSync(join(OUT, 'enums.md'), enumsMd);

// ---- report.md

const allRuns = TOOLS.flatMap((t) => toolRuns[t]);
const durations = allRuns.map((r) => r.meta.duration_ms).sort((a, b) => a - b);
const pct = (p) => durations[Math.min(durations.length - 1, Math.floor(durations.length * p))];

function countBy(tool, fn) {
  const m = new Map();
  for (const r of toolRuns[tool]) {
    if (r.result == null) continue;
    const k = fn(r.result);
    if (k === undefined) continue;
    m.set(k, (m.get(k) ?? 0) + 1);
  }
  return [...m.entries()].sort((a, b) => b[1] - a[1]);
}

function engineTable() {
  const byEngine = new Map();
  for (const run of toolRuns.search) {
    for (const t of run.result?.engine_telemetry ?? []) {
      let e = byEngine.get(t.name);
      if (!e) {
        e = { ok: 0, error: 0, skipped: 0, kept: 0, errors: new Map() };
        byEngine.set(t.name, e);
      }
      if (t.outcome === 'ok') e.ok += 1;
      else if (t.outcome === 'skipped') e.skipped += 1;
      else e.error += 1;
      e.kept += t.dedup_kept ?? 0;
      if (t.error) e.errors.set(t.error, (e.errors.get(t.error) ?? 0) + 1);
    }
  }
  return [...byEngine.entries()]
    .sort((a, b) => b[1].ok + b[1].error - (a[1].ok + a[1].error))
    .map(([name, e]) => {
      const top = [...e.errors.entries()].sort((a, b) => b[1] - a[1])[0];
      return `| ${name} | ${e.ok} | ${e.error} | ${e.skipped} | ${e.kept} | ${top ? `\`${truncate(top[0], 50)}\` ×${top[1]}` : ''} |`;
    });
}

function degradationBanner() {
  const parsed = toolRuns.search.filter((r) => r.result != null);
  if (!parsed.length) return [];
  const empty = parsed.filter((r) => (r.result.results?.length ?? 0) === 0).length;
  const ratio = empty / parsed.length;
  if (ratio < 0.2) return [];
  return [
    `> ⚠️ **Degraded capture.** ${empty}/${parsed.length} (${Math.round(ratio * 100)}%) search runs returned zero results.`,
    '> This machine egresses from a datacenter IP, so DuckDuckGo serves a captcha (HTTP 202)',
    '> and several engines trip their breakers. The failure envelopes captured here are',
    '> real and worth matching, but the *healthy* SERP shape is under-represented.',
    '> See README.md — the three parity layers — for what this does and does not block.',
    '',
  ];
}

const report = [
  '# Baseline capture report',
  '',
  `Generated: ${new Date().toISOString()}`,
  `Reference: wigolo ${allRuns[0]?.meta.wigolo_version ?? '?'} (\`${allRuns[0]?.meta.wigolo_entry ?? 'n/a'}\`)`,
  '',
  ...degradationBanner(),
  '## Capture health',
  '',
  '| tool | runs | parsed | timed out | median ms | p90 ms |',
  '|---|---|---|---|---|---|',
  ...TOOLS.map((tool) => {
    const runs = toolRuns[tool];
    const d = runs.map((r) => r.meta.duration_ms).sort((a, b) => a - b);
    return `| ${tool} | ${runs.length} | ${runs.filter((r) => r.result != null).length} | ${runs.filter((r) => r.meta.timed_out).length} | ${d[Math.floor(d.length / 2)] ?? 0} | ${d[Math.floor(d.length * 0.9)] ?? 0} |`;
  }),
  '',
  '## search: observed envelopes',
  '',
  '| field | values | count |',
  '|---|---|---|',
  ...countBy('search', (r) => r.status).map(([k, v]) => `| status | \`${k}\` | ${v} |`),
  ...countBy('search', (r) => r.reason).map(([k, v]) => `| reason | \`${k}\` | ${v} |`),
  '',
  '## search: result-set shape',
  '',
  '| results count | runs |',
  '|---|---|',
  ...countBy('search', (r) => r.results?.length).map(([k, v]) => `| ${k} | ${v} |`),
  '',
  '## search: engine reliability',
  '',
  '| engine | ok | error | skipped | contributed | top error |',
  '|---|---|---|---|---|---|',
  ...engineTable(),
  '',
  '## fetch: tier distribution',
  '',
  '| fetch_method | runs |',
  '|---|---|',
  ...countBy('fetch', (r) => r.fetch_method ?? '(absent)').map(([k, v]) => `| \`${k}\` | ${v} |`),
  '',
  '## fetch: failures',
  '',
  '| error | runs |',
  '|---|---|',
  ...countBy('fetch', (r) => r.error).map(([k, v]) => `| \`${truncate(k, 80)}\` | ${v} |`),
  '',
  '## Latency distribution (all runs)',
  '',
  `- min ${durations[0]}ms`,
  `- p50 ${pct(0.5)}ms`,
  `- p90 ${pct(0.9)}ms`,
  `- max ${durations[durations.length - 1]}ms`,
  '',
  '## Findings',
  '',
  '### 1. Three surfaces, one payload — `warning` becomes `notice` over MCP',
  '',
  'The CLI prints the tool result verbatim, so a degraded search carries a',
  '`warning` field. The MCP server does not: `buildSearchContentBlocks` strips',
  '`warning` and re-emits it as `notice`, merging with any existing `notice`.',
  '`format=stream_answer` reshapes the whole envelope again into `{ stream, ...rest }`.',
  '',
  'A caller that switches from CLI to MCP sees the same data under a different',
  'key. The port implements all three projections explicitly rather than treating',
  '"the JSON" as one thing.',
  '',
  '### 2. A failure has two shapes, chosen by surface',
  '',
  'Over the CLI, `fetch` returns its normal payload with prose in `error` and no',
  '`stage`. Over MCP it returns `{ error, error_reason, stage }` where `error` is a',
  'machine code. Both are contract. See specs/core/response-contract.',
  '',
  '### 3. `evidence_score.components.cross_encoder` is tier-dependent',
  '',
  '0 of 24 fast-tier runs contain it; every result in a full-tier run does. It is',
  '`Option<f64>`, present exactly when the reranker ran.',
  '',
  '### 4. `results` is always present and sometimes empty',
  '',
  'It appears in 59% of runs by run-count, because 41% of runs had no results. The',
  'key itself is always there. A run-based presence model would have typed it',
  '`Option<Vec<_>>` and broken every successful search. This is why the contract',
  'uses an instance denominator.',
  '',
  '### 5. The same path name means different things per tool',
  '',
  '`images[]` is `Vec<String>` of asset URLs in fetch and an array of objects in',
  'search. `links[]` is `Vec<String>` in fetch. A merged type set would have',
  'produced one wrong type for both, which is why the contract and the generated',
  'types are per-tool.',
  '',
  '### 6. `reason` looks required but is not',
  '',
  'Every captured response had a `reason` because no run produced `status: ok`. The',
  'reference emits `reason` only alongside `partial` / `empty` / `failed`. This is',
  'a coverage gap the source resolves; recorded as source-derived.',
  '',
  '### 7. `--force-refresh` on a cold cache degrades fast-tier latency 5×',
  '',
  'Fast-tier queries returned in ~2s initially, then ~11.5s consistently — engine',
  'pacing or breaker rest, not noise. Reproduce before deciding whether to copy it.',
  '',
  '### 8. Reference bug: page bodies are never cached on `search`',
  '',
  '`cacheContent failed: Database not initialized.` The content-fetch stage',
  'outlives database shutdown in the one-shot CLI path. Not ported; see',
  '`openspec/specs/core/parity/divergences.md` D-1.',
  '',
  '### 9. The browser tier is revision-pinned',
  '',
  '`playwright-core` in the reference pins chromium 1223. With only a newer host',
  'browser the tier is silently unavailable and full-tier searches hang past 120s',
  'auto-installing it mid-call. See D-2.',
  '',
  '### 10. DuckDuckGo is effectively dead from this host',
  '',
  '0 successful calls in 36 attempts. Bing carries the pool. Engine health and',
  'pacing are load-bearing, not decorative.',
  '',
].join('\n');
writeFileSync(join(OUT, 'report.md'), report);

// ---------------------------------------------------------------- --check

if (CHECK) {
  // `report.md` is excluded on purpose: it is prose about a capture (timestamps,
  // latency percentiles, findings) and will differ on every host. The three files
  // that carry the contract are what must be reproducible.
  const GUARDED = ['fields.json', 'fields.md', 'enums.md'];
  const drifted = [];
  for (const name of GUARDED) {
    const expected = join(CONTRACTS, name);
    const actual = join(OUT, name);
    if (!existsSync(expected)) {
      drifted.push(`${name}: missing from contracts/`);
      continue;
    }
    if (name.endsWith('.json')) {
      const a = JSON.parse(readFileSync(expected, 'utf8'));
      const b = JSON.parse(readFileSync(actual, 'utf8'));
      delete a.generated_at;
      delete b.generated_at;
      if (!isDeepStrictEqual(a, b)) drifted.push(`${name}: differs from a fresh derivation`);
    } else if (readFileSync(expected, 'utf8') !== readFileSync(actual, 'utf8')) {
      drifted.push(`${name}: differs from a fresh derivation`);
    }
  }

  if (drifted.length > 0) {
    console.error('contract regeneration check FAILED — contracts/ was hand-edited or is stale:');
    for (const d of drifted) console.error(`  ${d}`);
    console.error('\nRegenerate with `node parity/derive-contract.mjs` and commit the result.');
    process.exit(1);
  }
  console.log(`contract regeneration check ok (${GUARDED.length} files reproducible)`);
  process.exit(0);
}

console.log(`fields:  ${rows.length} paths`);
console.log(`enums:   ${enums.length}`);
console.log(`wrote    ${OUT}/{fields.json,fields.md,enums.md,report.md}`);
