## 1. Config and HTTP foundation

- [x] 1.1 Add `crates/ferret-config` with `Config::load()` resolving
  `env > file > default` under a `FERRET_` prefix, including `FERRET_DATA_DIR`
  (default `~/.ferret`) and `FERRET_MAX_RESPONSE_BYTES`. Verify:
  `cargo test -p ferret-config` covers precedence (env beats file beats default)
  and that an unparsable file is a startup error, not a silent default.

- [x] 1.2 Add `crates/ferret-http` with one shared client, a byte-capped body
  reader, and a per-request timeout. Verify: `cargo test -p ferret-http` covers
  (a) a body over the cap stops at the cap and reports truncation, (b) a body
  under the cap is read whole, (c) a timeout aborts rather than hanging.

## 2. Search vertical slice

- [x] 2.1 Add `crates/ferret-search` with the adapter trait, the registration
  entry (weight, quality, capabilities), and the closed engine-failure vocabulary
  (`challenge`, `rate-limit`, `timeout`, `error`). Verify: a unit test asserts a
  non-200 response maps to a failure and never panics, one case per vocabulary
  member.

- [x] 2.2 Implement the DuckDuckGo adapter against the Lite endpoint. Verify: a
  recorded-HTML unit test parses a fixture into results, and a captcha fixture
  maps to `challenge`.

- [x] 2.3 Implement the Bing adapter. Verify: same two cases against a recorded
  fixture, plus a test that an empty SERP yields zero results and no error.

- [x] 2.4 Implement parallel dispatch with the three budgets from design.md D3
  and a per-engine abort. Verify: a test with one fast and one hanging stub engine
  returns before the hang resolves and records the hung engine as timed out.

- [x] 2.5 Implement the engine ledger (one JSON file per engine, atomic write,
  rest window with remaining time). Verify: a test that a rate-limited engine is
  skipped by a second orchestrator instance in the same process, and a test that
  a corrupt ledger file is ignored rather than fatal.

- [x] 2.6 Implement intent classification erring toward `general`, plus the
  caller override. Verify: a table-driven test over representative queries asserts
  the vertical, and an override test asserts the caller's value wins.

- [x] 2.7 Implement reciprocal-rank fusion, per-result score components and
  normalisation. Verify: a synthetic test where one URL appears in both engines at
  rank 2 and another in one engine at rank 1, asserting the shared URL wins; plus
  a test that the top normalised score is `<= 1.0`.

- [x] 2.8 Assemble `SearchOutput`: `status`/`reason` from telemetry,
  `engine_warnings`, `engine_pool`, `engines_used` (contributors only), timings.
  Verify: one test per status case (`ok`, `partial`, `empty`, `failed`) built from
  stub engines, asserting the exact status/reason pair.

- [x] 2.9 Assert fast tier never reads a page. Verify: a test that the search path
  cannot reach the fetch crate — enforced by the dependency graph and by a test
  asserting `fetch_time_ms == 0` and no `markdown_content` on any result.

## 3. Fetch vertical slice

- [x] 3.1 Add `crates/ferret-fetch` with the tier enum, the escalation decision
  function and the terminal-outcome type. Verify: a table-driven test asserting
  the next rung for each observed signal (anti-bot status, challenge body, shell
  body, ordinary body, caller-forced render).

- [x] 3.2 Implement the HTTP rung: one GET through `ferret-http`, content-type
  dispatch, and a challenge/shell classifier. Verify: recorded fixtures for a
  normal page, a 403 challenge, and an empty shell produce `http`, escalation, and
  escalation respectively.

- [x] 3.3 Return `browser_unavailable` with a hint when escalation is wanted and
  no browser tier exists, and `tls_tier_unavailable` for the TLS rung. Verify: a
  test asserting the code, the stage, that `http_status` is not repurposed as the
  reason, and that the hint names an installable command.

- [x] 3.4 Implement extraction: one parse producing markdown, metadata and
  absolute links. Verify: a fixture test asserting markdown is non-empty for an
  article, that nav-only boilerplate does not dominate, that relative links become
  absolute, and that a body with no prose yields empty markdown and still succeeds.

- [x] 3.5 Assemble `FetchOutput` including `fetch_method`, `http_status`,
  `content_hash` and `cached: false`. Verify: the assembled payload deserializes
  into `ferret_core::FetchOutput` and passes the shape check when added to the
  golden directory as a synthetic capture.

## 4. Surfaces

- [x] 4.1 Add `crates/ferret-cli` with `search` and `fetch` subcommands, `--json`,
  and the exit-code contract (`0` / `1` / `2`). Verify: integration tests invoking
  the binary assert exactly one JSON value on stdout, empty stdout on a usage
  error, and the three exit codes.

- [x] 4.2 Add `crates/ferret-mcp` with the `search` and `fetch` tools, input
  structs deriving `JsonSchema`, and the stage-envelope error projection. Verify:
  a test connects over an in-memory transport, lists tools, calls each, and asserts
  the schemas are non-empty and a forced failure returns `{error, error_reason,
  stage}` flagged as an error.

- [x] 4.3 Implement the three projections in one place per surface, including
  `warning` -> `notice` for MCP and the `stream` reshape. Verify: a test asserting
  the CLI emits `warning`, MCP emits `notice`, an existing `notice` is merged, and
  the stream projection preserves every other field.

- [x] 4.4 Ensure stdout carries only protocol frames under `ferret mcp`. Verify:
  a test that starts the binary with stdout captured, logs during startup, and
  asserts every line on stdout parses as a protocol frame while the log appears on
  stderr.

## 5. Degradation parity

- [x] 5.1 Add a `parity live` subcommand that runs a given command for both
  binaries over the fast-tier fixture subset and records both outputs. Verify:
  `cargo run -p ferret-parity -- live --dry-run` lists the planned invocations
  without executing them.

- [x] 5.2 Implement the comparison from design.md D8: assert `status`, `reason`,
  the engine-name set and the warning-code set; report result-count band and URL
  overlap without asserting. Verify: a unit test feeding two synthetic outputs
  asserts a pass when status/reason/sets agree while URLs differ, and a fail when
  `reason` differs.

- [x] 5.3 Run it against the real fixtures and record the first result in the
  change directory as `live-parity-run.md`. Verify: the file exists, states the
  date, the egress conditions, the pass/fail per assertion, and names every
  divergence found.

## 6. Close-out

- [x] 6.1 Run `openspec validate m0-search-fetch-surfaces` with zero warnings.
  Verify: the command exits 0 with no `[WARNING]` lines.

- [x] 6.2 Confirm shape parity, regeneration guard and the full test suite still
  pass after the new crates land. Verify: `cargo test --workspace`,
  `cargo run -q -p ferret-parity -- check`, and
  `node parity/derive-contract.mjs --check` all exit 0.

- [x] 6.3 Document the new subcommands and the `FERRET_` config surface in
  `README.md`. Verify: the README names `ferret mcp`, `ferret search`, `ferret
  fetch`, and every environment variable the config crate reads.

## Workflow follow-up

- Archive this change once degradation parity has been run at least once and its
  result recorded, so `openspec/specs/{core,search,fetch}/*` become the standing
  contract for `m1`.
- Carry forward: `m1` must measure `dom_smoothie` extraction against the captured
  fetch goldens, because this change deliberately does not set that threshold.

## 7. Browser tier (added as a spec delta during apply)

- [x] 7.1 Add `BrowserManager` with two sources only — a managed build and an
  explicit `FERRET_BROWSER_PATH` — and no system probe. Verify:
  `cargo test -p ferret-fetch browser::` covers resolve, pin preference, version
  drift, and the unavailable hint.

- [x] 7.2 Implement the Chrome for Testing index read, per-platform URL selection
  and atomic install (temp archive → staging → rename). Verify:
  `cargo test -p ferret-fetch browser::cft::` covers platform mapping, index keys,
  URL selection, prefix stripping, multi-root rejection, and zip-slip rejection.

- [x] 7.3 Implement the CDP session: fresh temp profile, safety switches, content
  stability polling, identity probe, deterministic close. Verify: the acceptance
  run below, plus `cargo test -p ferret-fetch` staying green.

- [x] 7.4 Add `ferret browser install` and `ferret browser list`. Verify:
  `ferret browser list --json` reports no browser and exits 1 when nothing is
  installed; the JSON names the pinned version and the root.

- [x] 7.5 Acceptance: a rendered page yields real content.
  `FERRET_BROWSER_PATH=<chrome> ferret fetch "https://www.bing.com/search?q=tokio+rust" --render-js --json`
  exits 0, reports `fetch_method: "browser"`, and the markdown contains
  `Tokio - An asynchronous Rust runtime`. Measured: 4 057–6 705 characters
  depending on how much Bing renders in the window.

### First live run: 7/19 agreed

Twelve disagreements, one dominant cause: this port's engine lane has no
TLS/session continuity, so Bing serves it unrelated pages and the off-query guard
correctly empties the set. Three fixtures invert (the port wins via Wikipedia, once
by being too willing on a nonsense query). Analysis in `live-parity-analysis.md`;
it corrects design.md A7 and makes the TLS rung the first task of the next change.

### Not verified here

- The real download path. This host reaches the endpoint at ~115 KB/s, so a 198 MB
  archive is a 30-minute wait. URL construction, extraction, permissions and
  failure modes are unit-tested against synthetic archives; the live download has
  not been run. First task for whoever picks this up on a normal connection:
  `ferret browser install` and compare `ferret browser list` before and after.
