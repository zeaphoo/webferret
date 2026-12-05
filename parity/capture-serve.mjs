#!/usr/bin/env node
/**
 * Serve-surface parity capture.
 *
 * `capture.mjs` records one-shot CLI responses. The HTTP daemon cannot be
 * captured that way: it has no exit, its responses are (method, path, status,
 * body) tuples, and half of what it says is an error envelope. So this script
 * starts the reference daemon, waits for `/health`, replays a fixed list of
 * requests, and records each one.
 *
 * The requests are chosen so the comparison is meaningful rather than lucky:
 *
 * - two success routes that touch no network at all (`/health`, `/v1/diff`),
 * - the two documents a client discovers the API with (`/v1/tools`,
 *   `/openapi.json`),
 * - one refusal per class: an unknown path, a known path with the wrong method,
 *   a body that fails validation, and — with a token configured — a missing
 *   bearer header.
 *
 * Usage:
 *   node parity/capture-serve.mjs              # capture (skips existing)
 *   node parity/capture-serve.mjs --force      # recapture everything
 *   node parity/capture-serve.mjs --port 8791  # pick the port
 */

import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(HERE, '..');
const ENTRY_CACHE = join(HERE, 'wigolo-entry.txt');
const DATA_DIR = join(HERE, '.wigolo-serve');
const OUT_DIR = join(HERE, 'golden', 'serve');

const args = process.argv.slice(2);
let port = 8791;
let force = false;
for (let i = 0; i < args.length; i++) {
  if (args[i] === '--port') port = Number(args[++i]);
  else if (args[i] === '--force') force = true;
  else {
    console.error(`unknown argument: ${args[i]}`);
    process.exit(2);
  }
}

function entryPath() {
  if (process.env.WIGOLO_ENTRY) return process.env.WIGOLO_ENTRY;
  if (existsSync(ENTRY_CACHE)) return readFileSync(ENTRY_CACHE, 'utf8').trim();
  console.error('no wigolo entry: run capture.mjs once, or set $WIGOLO_ENTRY');
  process.exit(1);
}

/**
 * The request list. `token` requests expect an auth failure: the daemon runs
 * with `WIGOLO_API_TOKEN` set to a known value and the request omits or
 * misstates it.
 */
const REQUESTS = [
  { id: 's01-health', method: 'GET', path: '/health', note: 'the liveness probe: no auth, no store' },
  {
    id: 's02-tools',
    method: 'GET',
    path: '/v1/tools',
    note: 'the discovery index a client reads to learn the tool names',
  },
  {
    id: 's03-openapi',
    method: 'GET',
    path: '/openapi.json',
    note: 'the OpenAPI document: paths, methods and the error envelope schema',
  },
  {
    id: 's04-diff-ok',
    method: 'POST',
    path: '/v1/diff',
    // The MCP/REST shape, which is objects with a `markdown` field — not the CLI's plain
    // strings. Sending strings here is itself a capture (see s04b) because the refusal is
    // what a client writing the CLI shape against the REST API would see.
    body: { old: { markdown: 'alpha\nbeta\ngamma' }, new: { markdown: 'alpha\nBETA\ngamma' } },
    note: 'a success route that touches no network: the same pair of bodies as the CLI diff captures',
  },
  {
    id: 's04b-diff-cli-shape',
    method: 'POST',
    path: '/v1/diff',
    body: { old: 'alpha\nbeta', new: 'alpha\nBETA' },
    note: 'the CLI shape sent to the REST route: refused, because REST takes objects',
  },
  {
    id: 's05-unknown-path',
    method: 'GET',
    path: '/v1/nope',
    note: 'an unknown path under /v1: 404 with the error envelope, not an empty 200',
  },
  {
    id: 's06-wrong-method',
    method: 'GET',
    path: '/v1/diff',
    note: 'a known tool route with the wrong method: 405 naming the verb it wants',
  },
  {
    id: 's07-invalid-body',
    method: 'POST',
    path: '/v1/diff',
    body: { old: 1, new: 2 },
    note: 'a body that fails validation: 400 with a machine code, not a stack trace',
  },
  {
    id: 's08-missing-token',
    method: 'GET',
    path: '/v1/tools',
    note: 'a token is configured and the request has none: 401, before any body read',
    withToken: false,
  },
  {
    id: 's09-root',
    method: 'GET',
    path: '/',
    note: 'the bare root: 404, because the daemon has no HTML landing page',
  },
];

const TOKEN = 'parity-capture-token';

async function waitForHealth(base, timeoutMs = 60_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${base}/health`, { headers: { 'x-capture': 'probe' } });
      if (res.status === 200) return true;
    } catch {
      /* not up yet */
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  return false;
}

function keepHeaders(headers) {
  // Only the headers that carry meaning for a client. `date`, `connection` and
  // content-length are transport noise and differ on every run.
  const out = {};
  for (const name of ['content-type', 'allow', 'www-authenticate']) {
    const v = headers.get(name);
    if (v !== null) out[name] = v;
  }
  return out;
}

async function main() {
  const entry = entryPath();
  mkdirSync(OUT_DIR, { recursive: true });
  mkdirSync(DATA_DIR, { recursive: true });

  const child = spawn(process.execPath, [entry, 'serve', '--port', String(port)], {
    env: {
      ...process.env,
      WIGOLO_DATA_DIR: DATA_DIR,
      WIGOLO_API_TOKEN: TOKEN,
      WIGOLO_TELEMETRY: 'off',
      NO_COLOR: '1',
      FORCE_COLOR: '0',
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let stderr = '';
  child.stderr.on('data', (d) => {
    stderr += String(d);
  });
  child.stdout.on('data', (d) => {
    stderr += String(d);
  });

  const base = `http://127.0.0.1:${port}`;
  const up = await waitForHealth(base);
  if (!up) {
    child.kill('SIGKILL');
    console.error('daemon never answered /health. stderr tail:\n' + stderr.slice(-2000));
    process.exit(1);
  }

  let captured = 0;
  for (const req of REQUESTS) {
    const outPath = join(OUT_DIR, `${req.id}.json`);
    if (!force && existsSync(outPath)) {
      console.log(`  ${req.id}  skip (exists)`);
      continue;
    }
    const headers = {};
    if (req.withToken !== false) headers.authorization = `Bearer ${TOKEN}`;
    if (req.method === 'POST') headers['content-type'] = 'application/json';
    const started = Date.now();
    let res;
    let bodyText = '';
    let fetchError = null;
    try {
      res = await fetch(base + req.path, {
        method: req.method,
        headers,
        ...(req.method === 'POST' ? { body: JSON.stringify(req.body ?? {}) } : {}),
      });
      bodyText = await res.text();
    } catch (err) {
      fetchError = String(err);
    }
    const durationMs = Date.now() - started;

    let parsed = null;
    let parseError = null;
    try {
      parsed = bodyText ? JSON.parse(bodyText) : null;
    } catch (err) {
      parseError = String(err);
    }

    const record = {
      meta: {
        id: req.id,
        method: req.method,
        path: req.path,
        note: req.note,
        request_headers: Object.keys(headers),
        request_body: req.body ?? null,
        captured_at: new Date().toISOString(),
        wigolo_entry: entry,
        duration_ms: durationMs,
        fetch_error: fetchError,
        parse_error: parseError,
        auth: req.withToken === false ? 'omitted' : 'bearer',
      },
      status: res?.status ?? null,
      headers: res ? keepHeaders(res.headers) : {},
      result: parsed,
      raw_body: bodyText.length > 200_000 ? bodyText.slice(0, 200_000) : bodyText,
    };
    writeFileSync(outPath, JSON.stringify(record, null, 2) + '\n');
    console.log(`  ${req.id}  ${record.status}  ${bodyText.length}B  ${durationMs}ms`);
    captured += 1;
  }

  child.kill('SIGTERM');
  await new Promise((r) => setTimeout(r, 500));
  if (!child.killed) child.kill('SIGKILL');
  console.log(`\ncaptured ${captured}/${REQUESTS.length} (` + ROOT + ')');
}

main();
