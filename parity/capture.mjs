#!/usr/bin/env node
/**
 * Parity baseline capture.
 *
 * Runs the reference implementation (wigolo 0.3.5) against a fixed fixture set
 * and records the exact wire output. The result is the ground truth that
 * webferret's Rust implementation is measured against, and the source from
 * which the response contract is mechanically derived.
 *
 * Usage:
 *   node parity/capture.mjs --tool extract
 *   node parity/capture.mjs --tool search
 *   node parity/capture.mjs --tool fetch
 *   node parity/capture.mjs --tool all --force
 *   node parity/capture.mjs --tool extract
 *   node parity/capture.mjs --tool search --only g01,e01
 *
 * Resolution order for the wigolo entrypoint:
 *   1. --wigolo <path>              explicit dist/index.js or a directory
 *   2. $WIGOLO_ENTRY                env var
 *   3. ./parity/wigolo-entry.txt    cached path from a previous run
 *   4. auto-detect (npx cache, source repo, global install)
 *
 * Captures are idempotent: an entry is skipped when its golden file exists,
 * unless --force is passed.
 */

import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { homedir } from 'node:os';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(HERE, '..');
const ENTRY_CACHE = join(HERE, 'wigolo-entry.txt');
const DATA_DIR = join(HERE, '.wigolo-baseline');
// `watch` persists jobs and re-fetches on a schedule, so its captures get their own store:
// writing them into the baseline would change the `cache stats` goldens.
const WATCH_DATA_DIR = join(HERE, '.wigolo-watch');

// ---------------------------------------------------------------- args

function parseArgs(argv) {
  const out = { tool: 'all', force: false, fresh: false, only: null, wigolo: null, timeout: 180_000 };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const next = () => argv[++i];
    if (a === '--tool') out.tool = next();
    else if (a === '--force') out.force = true;
    else if (a === '--fresh') out.fresh = true;
    else if (a === '--only') out.only = new Set(next().split(',').map((s) => s.trim()));
    else if (a === '--wigolo') out.wigolo = next();
    else if (a === '--timeout') out.timeout = Number(next());
    else if (a === '-h' || a === '--help') {
      console.log('usage: capture.mjs [--tool search|fetch|all] [--force] [--fresh] [--only id,id] [--wigolo path] [--timeout ms]');
      process.exit(0);
    } else {
      console.error(`unknown argument: ${a}`);
      process.exit(2);
    }
  }
  return out;
}

// ---------------------------------------------------------------- wigolo discovery

function looksLikeWigoloEntry(p) {
  if (!p || !existsSync(p)) return false;
  try {
    const pkg = JSON.parse(readFileSync(join(dirname(p), '..', 'package.json'), 'utf8'));
    return pkg.name === 'wigolo';
  } catch {
    return false;
  }
}

function versionOfEntry(p) {
  try {
    const pkg = JSON.parse(readFileSync(join(dirname(p), '..', 'package.json'), 'utf8'));
    return String(pkg.version ?? '0.0.0');
  } catch {
    return '0.0.0';
  }
}

/** Compare two semver-ish strings numerically. */
function cmpVersion(a, b) {
  const pa = a.split(/[.+-]/).map((x) => Number.parseInt(x, 10) || 0);
  const pb = b.split(/[.+-]/).map((x) => Number.parseInt(x, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (d !== 0) return d;
  }
  return 0;
}

/**
 * Resolve the reference entrypoint. An explicit path wins unconditionally;
 * otherwise every discovered install competes and the highest version wins, so
 * a stale npx cache entry can never silently become the baseline.
 */
function findWigolo(explicit) {
  if (explicit) {
    const p = explicit.endsWith('.js') ? explicit : join(explicit, 'dist', 'index.js');
    if (!looksLikeWigoloEntry(p)) {
      throw new Error(`--wigolo ${explicit} is not a wigolo dist/index.js`);
    }
    writeFileSync(ENTRY_CACHE, p);
    return { entry: p, version: versionOfEntry(p) };
  }

  const candidates = [];
  if (process.env.WIGOLO_ENTRY) candidates.push(process.env.WIGOLO_ENTRY);
  if (existsSync(ENTRY_CACHE)) candidates.push(readFileSync(ENTRY_CACHE, 'utf8').trim());

  // npx cache: ~/.npm/_npx/<hash>/node_modules/wigolo/dist/index.js
  const npxRoot = join(homedir(), '.npm', '_npx');
  if (existsSync(npxRoot)) {
    for (const hash of readdirSafe(npxRoot)) {
      candidates.push(join(npxRoot, hash, 'node_modules', 'wigolo', 'dist', 'index.js'));
    }
  }
  // source checkout + global install
  candidates.push(join(homedir(), 'workspace', 'wigolo', 'dist', 'index.js'));
  candidates.push(join(homedir(), '.nvm', 'versions', 'node', process.version, 'lib', 'node_modules', 'wigolo', 'dist', 'index.js'));

  const found = [];
  for (const c of candidates) {
    if (!c) continue;
    const p = c.endsWith('.js') ? c : join(c, 'dist', 'index.js');
    if (looksLikeWigoloEntry(p)) found.push({ entry: p, version: versionOfEntry(p) });
  }
  if (found.length === 0) return null;

  found.sort((a, b) => cmpVersion(b.version, a.version));
  const best = found[0];
  writeFileSync(ENTRY_CACHE, best.entry);
  if (found.length > 1) {
    const others = found.slice(1).map((f) => `${f.version} @ ${f.entry}`).join(', ');
    console.log(`note: ${found.length} wigolo installs found; using ${best.version} (others: ${others})`);
  }
  return best;
}

function readdirSafe(p) {
  try {
    return readdirSync(p);
  } catch {
    return [];
  }
}

// ---------------------------------------------------------------- capture

function buildSearchArgs(entry, fresh) {
  const args = ['search', ...(Array.isArray(entry.query) ? entry.query : [entry.query])];
  args.push('--json');
  if (entry.tier === 'fast') args.push('--search-depth=fast');
  else args.push('--search-depth=balanced');
  for (const extra of entry.args ?? []) args.push(extra);
  if (fresh) args.push('--force-refresh');
  return args;
}

function buildSimilarArgs(entry) {
  const args = ['find-similar', entry.target, '--json'];
  for (const extra of entry.args ?? []) args.push(extra);
  return args;
}

function buildResearchArgs(entry) {
  const args = ['research', entry.question, '--json'];
  for (const extra of entry.args ?? []) args.push(extra);
  return args;
}

function buildWatchArgs(entry) {
  return ['watch', ...(entry.args ?? []), '--json'];
}

function buildAgentArgs(entry) {
  const args = ['agent', entry.prompt, '--json'];
  for (const extra of entry.args ?? []) args.push(extra);
  return args;
}

// Ops verbs (`status`, `health`, `doctor`, `verify`) are not tools: they take flags, not a
// subject, and their output describes the machine rather than a page. Their fixtures carry a
// literal argv for that reason.
function buildOpsArgs(entry) {
  return [...entry.argv];
}

function buildCacheArgs(entry) {
  return ['cache', ...(entry.args ?? []), '--json'];
}

function buildDiffArgs(entry) {
  const args = ['diff', '--json'];
  // `--old` and `--new` carry multi-line text, so each is one argv element.
  args.push('--old', entry.old);
  args.push('--new', entry.new);
  for (const extra of entry.args ?? []) args.push(extra);
  return args;
}

function buildCrawlArgs(entry, fresh) {
  const args = ['crawl', entry.url, '--json'];
  for (const extra of entry.args ?? []) args.push(extra);
  if (fresh) args.push('--force-refresh');
  return args;
}

function buildExtractArgs(entry, fresh) {
  const args = ['extract', entry.url, '--json', `--mode=${entry.mode}`];
  if (entry.css_selector) args.push(`--css-selector=${entry.css_selector}`);
  if (entry.multiple) args.push('--multiple');
  for (const extra of entry.args ?? []) args.push(extra);
  if (fresh) args.push('--force-refresh');
  return args;
}

function buildFetchArgs(entry, fresh) {
  const args = ['fetch', entry.url, '--json'];
  for (const extra of entry.args ?? []) args.push(extra);
  if (fresh) args.push('--force-refresh');
  return args;
}

function runCapture(entryPath, args, timeoutMs, dataDir = DATA_DIR, extraEnv = {}) {
  const started = Date.now();
  const r = spawnSync(process.execPath, [entryPath, ...args], {
    encoding: 'utf8',
    timeout: timeoutMs,
    maxBuffer: 64 * 1024 * 1024,
    env: {
      ...process.env,
      WIGOLO_DATA_DIR: dataDir,
      NO_COLOR: '1',
      FORCE_COLOR: '0',
      // Keep the baseline reproducible: no telemetry, no proxy surprises.
      WIGOLO_TELEMETRY: 'off',
      // Per-fixture pins. A fixture that depends on a reference feature this
      // port cannot represent (the ONNX reranker, say) names the setting that
      // turns it off, so the capture records the configuration it was taken in
      // instead of an environment variable nobody can see.
      ...(extraEnv ?? {}),
    },
  });
  const durationMs = Date.now() - started;

  let parsed = null;
  let parseError = null;
  const stdout = r.stdout ?? '';
  if (stdout.trim()) {
    try {
      parsed = JSON.parse(stdout);
    } catch (err) {
      parseError = String(err);
    }
  }

  return {
    durationMs,
    exitCode: r.status,
    signal: r.signal ?? null,
    timedOut: r.error?.code === 'ETIMEDOUT',
    spawnError: r.error ? String(r.error) : null,
    parseError,
    stdoutBytes: Buffer.byteLength(stdout),
    // Keep the tail only: wigolo logs a lot, and the interesting part is the end.
    stderrTail: (r.stderr ?? '').split('\n').slice(-40).join('\n'),
    result: parsed,
    rawStdout: parsed === null && stdout.trim() ? stdout.slice(0, 4000) : null,
  };
}

// ---------------------------------------------------------------- main

const opts = parseArgs(process.argv.slice(2));
const found = findWigolo(opts.wigolo);
if (!found) {
  console.error('could not locate a wigolo dist/index.js. Pass --wigolo <path> or set $WIGOLO_ENTRY.');
  process.exit(1);
}
const entry = found.entry;
console.log(`wigolo entry: ${entry} (v${found.version})`);
console.log(`data dir    : ${DATA_DIR}`);

const tools =
  opts.tool === 'all'
    ? ['search', 'fetch', 'extract', 'crawl', 'diff', 'find-similar', 'cache', 'watch', 'research', 'agent']
    : [opts.tool];
const summary = [];

for (const tool of tools) {
  const fixtureName = {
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
    ops: 'ops',
  }[tool];
  const fixturePath = join(HERE, 'fixtures', `${fixtureName}.json`);
  const fixtures = JSON.parse(readFileSync(fixturePath, 'utf8'));
  const items =
    fixtures.queries ??
    fixtures.urls ??
    fixtures.extracts ??
    fixtures.crawls ??
    fixtures.diffs ??
    fixtures.similars ??
    fixtures.caches ??
    fixtures.watches ??
    fixtures.researches ??
    fixtures.agents ??
    fixtures.ops;
  const outDir = join(HERE, 'golden', tool);
  mkdirSync(outDir, { recursive: true });

  console.log(`\n=== ${tool}: ${items.length} fixtures ===`);

  for (const item of items) {
    const id = item.id;
    if (opts.only && !opts.only.has(id)) continue;

    const outPath = join(outDir, `${id}.json`);
    if (!opts.force && existsSync(outPath)) {
      console.log(`  ${id}  skip (exists)`);
      continue;
    }

    const args =
      tool === 'search'
        ? buildSearchArgs(item, opts.fresh)
        : tool === 'extract'
          ? buildExtractArgs(item, opts.fresh)
          : tool === 'crawl'
            ? buildCrawlArgs(item, opts.fresh)
            : tool === 'diff'
              ? buildDiffArgs(item)
              : tool === 'find-similar'
                ? buildSimilarArgs(item)
                : tool === 'cache'
                  ? buildCacheArgs(item)
                  : tool === 'watch'
                    ? buildWatchArgs(item)
                    : tool === 'research'
                      ? buildResearchArgs(item)
                      : tool === 'agent'
                        ? buildAgentArgs(item)
                        : tool === 'ops'
                        ? buildOpsArgs(item)
                        : buildFetchArgs(item, opts.fresh);
    const capture = runCapture(
      entry,
      args,
      opts.timeout,
      tool === 'watch' ? WATCH_DATA_DIR : DATA_DIR,
      item.env,
    );

    const record = {
      meta: {
        id,
        tool,
        args,
        fixture: item,
        captured_at: new Date().toISOString(),
        wigolo_entry: entry,
        wigolo_version: found.version,
        duration_ms: capture.durationMs,
        exit_code: capture.exitCode,
        timed_out: capture.timedOut,
        spawn_error: capture.spawnError,
        env: item.env ?? null,
        parse_error: capture.parseError,
        stdout_bytes: capture.stdoutBytes,
      },
      result: capture.result,
      raw_stdout: capture.rawStdout,
      stderr_tail: capture.stderrTail,
    };
    writeFileSync(outPath, JSON.stringify(record, null, 2));

    const ok = capture.result !== null;
    const flag = capture.timedOut ? 'TIMEOUT' : ok ? 'ok' : `PARSE_FAIL(${capture.exitCode})`;
    console.log(`  ${id}  ${String(capture.durationMs).padStart(6)}ms  ${flag}`);
    summary.push({ tool, id, ok, ms: capture.durationMs, timedOut: capture.timedOut, exitCode: capture.exitCode });
  }
}

writeFileSync(join(HERE, 'capture-summary.json'), JSON.stringify({
  captured_at: new Date().toISOString(),
  wigolo_entry: entry,
  wigolo_version: found.version,
  runs: summary,
}, null, 2));

const okCount = summary.filter((s) => s.ok).length;
const totalMs = summary.reduce((a, s) => a + s.ms, 0);
console.log(`\ncaptured ${okCount}/${summary.length} in ${(totalMs / 1000).toFixed(1)}s`);
