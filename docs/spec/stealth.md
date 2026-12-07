# Stealth: a coherent desktop-Chrome fingerprint

`mode=stealth`, and `FERRET_STEALTH` for ordinary browser fetches, make the browser rung present
itself as a real desktop Chrome instead of a headless automation build. This is **fingerprint
coherence**, not a solver: nothing here answers a CAPTCHA, and no CAPTCHA-solving capability exists
in this build.

## Modes

| `FERRET_STEALTH` | behaviour |
|---|---|
| `off` | never harden; the browser is the managed build with its quiet flags |
| `auto` (default) | harden only when a lower tier was blocked by a challenge |
| `on` | harden every browser fetch, including a caller-forced `render_js` |

`mode=stealth` on a request forces hardening regardless of the setting, and changes *where* the
request starts: **static HTTP first**, then escalate into the hardened browser only when the body is
thin or a challenge shell. That is the reference's shape too — a wall is only worth a browser if the
cheap read proves it is there.

`auto` deliberately does **not** harden a benign escalation (an SPA shell, an error status, a
caller-forced render). A fresh hardened context costs a launch and a distinct fingerprint; paying that
for a page that merely needed JavaScript buys nothing.

`mode=stealth` bypasses the cache read: a stored wall is not a way past one. It is still written back
afterwards, like any other successful read.

## What hardening changes

| layer | change | tell it addresses |
|---|---|---|
| launch | `--disable-blink-features=AutomationControlled` | `navigator.webdriver === true` |
| launch | `--disable-infobars`, `--lang=en-US`, `--window-size=1280,800` | the infobar and a default small window |
| launch | `--use-gl=angle`, `--enable-webgl`, `--ignore-gpu-blocklist` | the `SwiftShader` unmasked renderer |
| launch | `--disable-gpu` is **removed** for a hardened session | it is what forces the software renderer |
| user agent | `HeadlessChrome` is replaced with `Chrome`, the real version kept | the product token that says "headless" |
| user agent | `Emulation.setUserAgentOverride` with the host's platform token and `en-US` | UA / `navigator.platform` disagreement |
| locale / timezone | `Emulation.setLocaleOverride`, `Emulation.setTimezoneOverride` | locale and clock disagreeing with the UA |
| init script | patches `navigator.webdriver`, `plugins`, `languages`, `window.chrome`, the notifications permission quirk | headless builds report these empty or absent |
| post-render check | the unmasked WebGL renderer is read and logged when it is software | a hardening that did not take, reported instead of assumed |

The platform token is compiled from the build target (`MacIntel`, `Win32`, `Linux x86_64`), so the
synthesized values agree with the host the browser actually runs on. A UA whose platform token
contradicts `navigator.platform` is the highest-signal cross-layer inconsistency a detector scores.

The timezone defaults to `America/New_York` (the reference's choice) and is configurable with
`FERRET_STEALTH_TIMEZONE`. No single value is right everywhere: the host zone is often UTC in a
container, and a fixed foreign zone can disagree with the egress IP. The zone is a knob, not a
pretence that one answer fits all hosts.

## The init script

Runs before every document (`Page.addScriptToEvaluateOnNewDocument`), with each patch guarded so one
failure does not abort the rest:

- `navigator.webdriver` → `undefined`;
- `navigator.languages` → `['en-US', 'en']`;
- `navigator.plugins` → three PDF-viewer entries with `item`/`namedItem`/`refresh`;
- `window.chrome.runtime` → `{}` when absent;
- `navigator.permissions.query('notifications')` → the real `Notification.permission` state.

Nothing is spoofed that the browser can answer truthfully. In particular **WebGL strings are not
rewritten from JS**: piecemeal spoofing de-coheres from the rest of the fingerprint (the vendor string
no longer matches the driver's real capabilities) and is separately detectable. The GPU path is
enabled at launch instead, and a host with no GPU keeps the SwiftShader renderer it honestly has —
which is logged.

## What this does not do

- **CAPTCHA solving.** There is no solver, no AI-vision challenge pass, and no automated checkbox
  gesture. `mode=stealth` may get past a passive bot wall; it cannot answer a challenge that requires
  a human.
- **Driver-level patching.** The dominant tell on 2026-era stacks is the driver's CDP footprint
  (`Runtime.enable` and friends). This build drives Chromium through `chromiumoxide`, not a patched
  driver, so that leak is **not** closed. It is the single largest remaining gap, and it is named
  here rather than papered over.
- **WebGL/Canvas spoofing.** See above: enabling the real GPU path is preferred to rewriting strings.
- **Human-like interaction.** No mouse-path, scroll or timing simulation.
- **A guaranteed outcome.** A wall may still block, and that is reported as `blocked_by_challenge`
  like any other failure.

## Divergence from the reference

| reference | here | why |
|---|---|---|
| dedicated stealth browser with `patchright` driver option | same managed build, standard driver | the patched driver pins a browser revision it neither installs nor owns, and a launch through it has no fallback; the gap is stated rather than half-closed |
| `--disable-features=IsolateOrigins,site-per-process` | not passed | it is a process-isolation downgrade with no measured anti-bot value; keeping site isolation on is the better default |
| browser channel (`chromium`/`auto`/`chrome`) | managed build only | a host Chrome of an unknown revision fails in the worst way (see `browser-session.md`) |
| headful option, humanize, autoPass, AI solve, hardcore preset | not implemented | out of scope for this change; each is a larger surface than a fingerprint |

## Acceptance

| pin | means |
|---|---|
| `auto` hardens only on a challenge; `off` never; `on` always | `lib::tests::hardening_follows_the_configured_mode` |
| `mode=stealth` starts at HTTP and skips the cache | `lib::tests::a_stealth_request_starts_cheap_and_skips_the_cache` |
| `HeadlessChrome` is the only token replaced | `stealth::tests::the_headless_token_is_the_only_thing_replaced` |
| the platform token matches the compiled host OS | `stealth::tests::the_platform_and_the_user_agent_agree` |
| launch args never disable the GPU | `stealth::tests::the_launch_args_do_not_disable_the_gpu` |
| the init script patches all four observable leaks, guarded | `stealth::tests::the_init_script_patches_the_observable_leaks` |
| a software renderer is recognised | `stealth::tests::a_software_renderer_is_recognised` |
| a real hardened page reports no `webdriver`, real plugins, a non-headless UA, and the host platform | `tests/browser_actions.rs::a_stealth_session_does_not_advertise_automation` (ignored: needs a browser) |
