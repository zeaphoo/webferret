# m9-ops-verbs

## Why

Ten tools answer questions about the web. Nothing answers questions about **this install** — and by
the time a search fails at 2 a.m., "which subsystem is broken" is the question that matters. The
reference ships four verbs for it: `status` (what this machine can do), `health` (is the daemon
alive), `doctor` (what is broken and what would fix it), `verify` (does the whole path work end to
end). Each is captured here: `o01`–`o04`.

The second half is a security gap this build has been carrying since `m6a-watch`. The SSRF guards
read the **hostname as written**, so a public name whose DNS record points at `169.254.169.254`
passes them — and `fetch`, unlike `watch`, was not running a guard at all. That is the static-record
bypass behind most instance-metadata credential theft, and it was named as deferred work in the
watch change's design. It is not deferred any more.

## What changes

- **`crates/ferret-ops`** — the four verbs, in four small modules: `status`, `health`, `doctor`,
  `verify`, plus `agents` (which MCP clients have this program wired into).
- **`ferret-fetch/src/ssrf.rs`** — `guard_serve_target` (a loopback refusal for a remote-exposed
  bind) and `guard_resolved_target` (every resolved address back through the literal guard), with an
  injectable `Resolver` so the decisions are pinned to addresses rather than to DNS.
- **`ferret-fetch/src/lib.rs`** — `fetch` now runs the literal guard, and then the resolved one.
  The literal half was missing entirely: `watch` had a guard, `fetch` had none.
- **`ferret-config`** — `daemon_host`/`daemon_port` (loopback and 3333, matching the reference) and
  `fetch_resolved_guard` (on; `FERRET_FETCH_RESOLVED_GUARD=0` reopens the bypass and is documented
  as diagnosis-only). One boolean parser now serves every flag, because three dialects had appeared.
- **`ferret-cli`** — `ferret status|health|doctor|verify [--json]`, with machine output on stdout and
  prose on stderr, exit codes that mean something.

## Explicitly not covered

- **`ferret serve`** — the HTTP daemon. Its surface is captured and waiting in
  `parity/golden/serve/` (10 requests: health, discovery, OpenAPI, a diff round trip, and four
  refusals), because capturing before building is this project's rule and the reference is version
  pinned. It needs the ten MCP tool handlers lifted out of `#[tool]` methods first, which is a
  refactor, not a wrapper — that is `m9a-rest-serve`.
- **`init` / `uninstall` / `warmup` / `tune` / `plugin` / `skills` / `auth` / `shutdown` / `daemon`**,
  and the reference's sidecar, Python environment, ONNX model and key store.
- **DNS rebinding.** The resolved guard closes the static-record case; it does not pin the socket to
  the validated address, so a record that changes between the check and the connection still wins.
  The reference pins (`createPinnedAgent`); this port does not, and says so in the code.

## What parity means here

Four captures, compared by shape and by every state that means the same thing on both machines, plus
the exit codes. Listed differences are exactly:

- `version`, `install_channel` — a different program with a different packaging story.
- `reranker` and `embeddings` — the reference has both, this build has neither, and it says
  `missing` rather than `ok`.
- `cache.pages` / `cache.bytes` and `agents[].path` — this machine's numbers and this operator's home
  directory.
- `health.error`'s sentence — the HTTP client's own words (`connection refused` here, `fetch failed`
  in Node).
- `doctor` details — this build has no sidecar to report on and one extra check that its ten
  migrations landed.

Nothing else differs, and `ops_parity.rs` asserts that the list above is exactly the list it skips.
