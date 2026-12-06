# Design

## D1 — An absent capability says so, in its own vocabulary

This build has no search sidecar, no cross-encoder and no embedding model. Three of the reference's
`status` fields describe exactly those, and the temptation is to report the reference's success value
for each so the status screen looks finished.

Instead: `searxng: "pending"` (the reference's own value for "not installed"), `reranker: "missing"`,
`embeddings: "missing"`. `doctor` carries the same three as `skipped` with a sentence each, and
`verify` reports `synthesis: skipped` — **not** `fail` — because a capability that does not exist is
not a broken install, and a `fail` would send an operator to fix something unfixable.

This is the rule `m8-agent` established for the tool surface, applied to the ops surface: the report
must not read better than the install.

## D2 — `verify`'s exit code is the contract, and `skipped` passes

`allPassed` is `hardFailureCount == 0`, and `hardFailureCount` counts `fail` only. That is the
reference's rule, and it is what makes `verify` usable in a CI job: a machine without a browser is not
a machine that fails verification, it is a machine that renders nothing.

The reference's `mcp-wiring` probe fails when a client has no entry, and so does this one — but the fix
it names is different, because there is no `init` here. The detail says to add the entry by hand. A
report whose only advice is a command this program does not have is a report that wastes a call.

## D3 — `doctor`'s fixable/fixes invariant

A check with `fixable: true` must have a matching entry in `fixes` carrying a command that would
change the state; a check with no such command is `fixable: false` and puts its advice in `detail`.
Asserted in both directions, because a `fixable: true` with no fix is advice the caller cannot take,
and a fix for an unfixable check is a command that does nothing.

One check (`data-dir`) has no fix by design: if the data directory is not writable, the fix is a file
permission on the operator's machine, and there is no command to print.

## D4 — Checks the reference does not have, named as additions

`doctor` runs `cache` and `engines` where the reference runs neither, and splits `reranker` out of the
reference's single `embeddings` check:

* **`cache`** — this port applies ten migrations. "Did they land" is a question with a real failure
  mode, and the reference's cache has one migration and cannot be in that state.
* **`engines`** — the reference splits its engine transport across two checks of its own; here it is
  one statement of which lane a search uses, so a failure can be traced to the plain client or the
  session lane.
* **`reranker`** — the reference folds it into `embeddings` ("model cached") because its reranker *is*
  a model. This build has neither, and one row each is what tells a reader which is missing.

`breakers` is the one reference check that is `skipped` here: the ledger is per-process, so there is
nothing on disk to report, and a check that always says "all closed" is a check that lies.

`ops_parity.rs` keeps a constant listing every added check, and fails if a check appears that is
neither the reference's nor on that list — an addition has to be a decision.

## D5 — The wire mixes conventions and we keep the mix

Reading `o01` and `o03` side by side: `status` rows use `displayName`, `doctor` uses `install_channel`
and `exitCode`. Two conventions, in one program. My first version tidied them (camel case everywhere),
and `ops_parity.rs` failed on the key set on its first run — which is the whole reason the test
compares key sets rather than "the fields I expected".

A port that normalises names breaks every parser written against the original while looking more
consistent. The names are the contract.

## D6 — The resolved-address guard: what it closes and what it does not

`guard_fetch_url` reads the host **as written**. `https://innocent.example/` passes it whatever its
record says. The resolved guard resolves the name and runs every returned address back through the
same literal guard — one policy, two spellings of the question, so the two cannot drift.

What it closes: a stale or attacker-controlled record pointing at `169.254.169.254` (credential
theft), at `10/8` (lateral movement), or at loopback under a remote-exposed bind (probing the box's own
services, including the daemon's admin surface).

What it does not: **redirect hops** and **rebinding**. The reference re-runs the guard on every hop and
pins the socket to the validated address; this port follows redirects inside the HTTP client, where
there is no hook, and does not pin. Both gaps are in the function's doc comment. A test that claimed
otherwise would be worse than the gap.

The resolver is a trait, not a direct `lookup_host` call, so the decisions are pinned to addresses:
"a public host resolving to metadata is refused" is a fact about the guard, not about what DNS says
today.

## D7 — `fetch` had no SSRF guard at all

Found while testing the resolved guard: `fetch http://metadata.google.internal/` went to the network.
The guards lived in `watch` (since `m6a-watch`) and nowhere else, so the literal half was missing from
the tool whose entire job is fetching URLs.

The guard now runs in `Fetcher::fetch`, after the cache lookup (a served row dialled nothing, so
refusing it would refuse a page already on disk) and before the ladder. Loopback stays allowed — the
documented local-dev promise — and `169.254/16` stays refused in every mode, including with
`FERRET_FETCH_ALLOW_PRIVATE=1`, because instance metadata is never a fetch target.

Four offline tests: a metadata alias, a link-local address with the LAN opt-in, loopback still getting
through to the socket, and a non-http scheme.

## D8 — One boolean parser for every flag

Three dialects had appeared in `ferret-config` — one inline `match` for `cache_enabled`, another for
`fetch_allow_private`, and nothing for the rest. Adding two more knobs would have made five. One
`parse_flag` now serves all of them, and a nonsense value is an error naming the field rather than a
silent default.

## D9 — Machine output on stdout, prose on stderr

Every ops verb writes JSON to stdout under `--json` and nothing else; prose goes to stderr. That is the
reference's rule and it is the only way `ferret status --json | jq` works. Stated in a comment at the
one call site that could break it.

## Risks

| risk | mitigation |
|---|---|
| a status screen that reads better than the install | absent subsystems report `missing`/`skipped`; asserted in unit *and* parity tests |
| the resolved guard seen as covering redirects | named in the function's doc comment and in the proposal's not-covered list |
| `verify` used as a CI gate on a machine with no network | `fail` on search is honest; `skipped` counts as pass so a browserless machine still verifies |
| an added doctor check slipping in unrecorded | `ADDED_CHECKS` constant in `ops_parity.rs` |
| the serve captures going stale before `m9a` | the reference is version pinned by `parity/reference-entry.txt`, and each capture records its version |
