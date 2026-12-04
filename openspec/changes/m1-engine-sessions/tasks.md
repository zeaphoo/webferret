## 1. The impersonating transport

- [x] 1.1 Add `crates/ferret-tls` with a `Session` type: pinned profile, per-instance
  cookie jar, `get`/`post_form` with the same shapes as `ferret-http`. Verify:
  `cargo test -p ferret-tls` covers profile pinning (two instances report the same
  profile) and jar isolation (a cookie set on one is absent from another).

- [x] 1.2 Implement the once-only warm-up with a per-session flag and a capped
  budget, where a warm-up failure is logged and does not fail the query. Verify: a
  test with a stub origin asserts one visit for N queries, and that a failing
  warm-up still lets the query run.

- [x] 1.3 Report the transport per engine (`tls` or `degraded`) through the engine
  outcome and into `engine_telemetry`. Verify: a unit test asserts the field appears
  and that the closed failure vocabulary is unchanged.

## 2. Route engines through it

- [x] 2.1 Give `Engine` access to a session instead of a bare HTTP client, keeping
  the plain client as the fallback when `ferret-tls` cannot build. Verify:
  `cargo test -p ferret-search` still passes unmodified, proving the failure
  vocabulary did not move.

- [x] 2.2 Port Bing and DuckDuckGo to the sessioned transport, each with its own
  warm-up target. Verify: adapter unit tests parse the same recorded fixtures as
  before, with no assertion changes.

- [x] 2.3 Keep Wikimedia on the plain client and record why in a comment: it is a
  public JSON API with a published UA policy, and impersonating a browser to call it
  would be a needless lie that its policy asks against.

## 3. Measure the movement

- [x] 3.1 Re-run `parity live` and record the new agreement count next to the old
  one. Verify: the new run file exists in the change directory and states both
  numbers.

- [x] 3.2 Analyse every remaining difference and classify it as transport-shaped or
  scope-shaped. Verify: the analysis names each fixture and its class, and states
  which of the two the next change should own.

## 4. Close-out

- [x] 4.1 `openspec validate` with zero warnings, full test suite, clippy, shape
  parity and the regeneration guard. Verify: all five commands exit 0.

- [x] 4.2 Document `FERRET_ENGINE_PROFILE` and `FERRET_ENGINE_PLATFORM` in the
  README's configuration table. Verify: both appear, with their defaults.
  (`FERRET_ENGINE_TRANSPORT` was dropped: the transport is chosen by whether a
  session builds, not by configuration — a knob that only exists to switch a
  fallback off would invite running the broken path on purpose.)

## Workflow follow-up

- Archive once 3.1 and 3.2 are recorded, so `openspec/specs/search/engine-sessions`
  becomes the standing requirement.
- If agreement does not move, do not keep tuning profiles: report the negative result
  and reconsider whether the difference was ever transport-shaped.

## Outcome

Acceptance was **15/19; not met.** With `--repeat 3`, 1 of 6 sampled fixtures agrees
and 5 disagree at 3/3 stability on both sides — a systematic difference that TLS
profiles, warm-up and query shape do not explain. Full account in `design.md`,
numbers in `live-parity-repeated.md`.

The instrument was fixed as a result: `--repeat N` takes a modal verdict per side
and reports stability, because the reference was observed returning results on two
of three identical runs and the single-sample comparison had reported that as a
finding.

Residual hypothesis, for whoever picks this up: the reference's `EngineSession` is
created once and its connection is warm across queries; connection reuse between the
warm-up and the query has not been verified here. That is a measurement to make, not
a profile to try.
