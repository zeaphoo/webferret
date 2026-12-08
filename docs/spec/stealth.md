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
| launch | `--enable-automation` is **not passed**: the driver's whole default set is dropped (`disable_default_args`) and re-stated without it | the automation flag, its infobar, and the automation-only behaviour behind both |
| launch | `--disable-blink-features=AutomationControlled` | `navigator.webdriver === true` |
| launch | `--disable-infobars`, `--lang=en-US`, `--window-size=1280,800` | the infobar and a default small window |
| launch | `--use-gl=angle`, `--enable-webgl`, `--ignore-gpu-blocklist` | the `SwiftShader` unmasked renderer |
| launch | `--disable-gpu` is **removed** for a hardened session | it is what forces the software renderer |
| user agent | `HeadlessChrome` is replaced with `Chrome`, the real version kept | the product token that says "headless" |
| automation flag | `Emulation.setAutomationOverride(false)` | a browser that still thinks it is automated, whatever the command line said |
| user agent | `Emulation.setUserAgentOverride` with the host's platform token, `en-US`, **and** matching `userAgentMetadata` | UA / `navigator.platform` disagreement, and UA-CH answering differently from the UA string |
| locale / timezone | `Emulation.setLocaleOverride`, `Emulation.setTimezoneOverride` | locale and clock disagreeing with the UA |
| layout | `Emulation.setDeviceMetricsOverride` (viewport = `screen` = 1280×800, DPR 1) | a window larger than its own screen, or a default 800×600 display |
| focus | `Emulation.setFocusEmulationEnabled(true)` | a background page reporting `document.hasFocus() === false` |
| init script | `navigator.webdriver` → `false`, `navigator.languages`, the notifications permission quirk, **on the prototypes**, with native-looking getters | own properties on `navigator`, `undefined` instead of `false`, and a patched getter whose `toString()` shows source |
| driver reads | every evaluation moves into an isolated world, and `Runtime` is switched off before the document runs | a driver that serialises the document from the page's own realm, and a CDP client listening to the page's console |
| extension | an inert MV3 extension is loaded, so `window.chrome.runtime` is the real object | a page that calls `chrome.runtime.sendMessage` and finds a `{}` |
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
failure does not abort the rest. Three rules, each of which is a rule because breaking it is a tell:

1. **Prototypes, not instances.** `Object.defineProperty(navigator, 'webdriver', …)` leaves an own
   property, and `Object.getOwnPropertyNames(navigator)` is a one-line check. The real descriptors
   live on `Navigator.prototype` / `Permissions.prototype`.
2. **Native-looking getters.** A getter whose `toString()` shows source is a tell even when the value
   is right, so `Function.prototype.toString` answers `[native code]` for the functions this script
   installs — and for itself.
3. **`false`, not `undefined`.** A desktop Chrome that is not being driven reports
   `navigator.webdriver === false`. `undefined` is the shape of a patch, not of a browser.

Patches: `Navigator.prototype.webdriver` → `false`; `Navigator.prototype.languages` →
`['en-US', 'en']`; `Permissions.prototype.query('notifications')` → the real
`Notification.permission` state.

Nothing is spoofed that the browser can answer truthfully, and **a surface the browser already
answers correctly is not touched at all**:

- **`navigator.plugins` / `mimeTypes` are not fabricated.** The browser reports its own (5 and 2 on
  the build this was measured on). The previous version replaced them with a three-entry fake whose
  `enabledPlugin` links and `length` did not round-trip — more detectable than the absence it was
  meant to fill.
- **`window.chrome.runtime` is not fabricated — it is made real.** A hardened session loads an inert
  MV3 extension (no content scripts, no permissions, no background worker) whose
  `externally_connectable` lists `<all_urls>`; that is exactly the configuration under which Chrome
  gives a web page `chrome.runtime`. The cost is honest: a page can see that *an* extension is
  installed, because one is.
- **WebGL strings are not rewritten from JS.** Piecemeal spoofing de-coheres from the rest of the
  fingerprint and is separately detectable. The GPU path is enabled at launch instead, and a host
  with no GPU keeps the SwiftShader renderer it honestly has — which is logged.

## Where the driver's reads happen

The driver's own evaluation path is `Runtime.evaluate` against the page's **main world** — the realm
the page's scripts run in. A page can wrap the globals a driver touches
(`XMLSerializer.prototype.serializeToString` is the cheapest) and watch a caller that is not its own
code, and a client that keeps `Runtime` enabled is what a console trap catches.

So this build does neither:

* every read — the document, the doctype, text length, the WebGL probe, scroll and drag — runs in an
  **isolated world** created with `Page.createIsolatedWorld`, which is a separate realm over the same
  DOM. `window` is not shared, which costs nothing here because no page variable is ever read;
* `Runtime.disable` is sent before the document's own scripts run, so no client is listening while
  they execute. The world's context id comes from `createIsolatedWorld` directly, not from
  `Runtime.executionContextCreated`, so the domain is not needed.

A test pins the invariant from the source side: `page.evaluate` and `page.content` — the two calls
that fill in the main world's context id — may not appear anywhere in the crate.

The probe page measures it: it hooks `XMLSerializer.prototype.serializeToString` to write a
`<meta name="ferret-main-world-read">` marker into the DOM, so a driver that serialises the document
from the page's realm writes the marker into the very HTML it returns. Before this layer the marker
appears (with the driver's stack); after it, it does not.

## What it looks like from inside

`testdata/stealth/detect/probes.html` runs the probes a detector runs and writes them as base64 into
`#report`; `tests/stealth_probes.rs` asserts the contract and prints the rest. Measured on Chromium
157 (snap), before and after this layer:

| probe | before | after |
|---|---|---|
| `navigator.webdriver` | `undefined` (own property) | `false` |
| `Object.getOwnPropertyNames(navigator)` | `["webdriver","languages","plugins"]` | `[]` |
| patched getter stringifies as source | no (real descriptor shadowed) | no |
| `navigator.userAgentData.brands` | `[]` (UA overridden, hints emptied) | `["Chromium=157","Google Chrome=157","Not_A Brand=99"]` |
| UA-CH platform / architecture / bitness | `""` / `""` / `""` | `Linux` / `x86` / `64` |
| `screen` / viewport | `800×600` / `800×600` | `1280×800` / `1280×800` |
| `document.hasFocus()` | `true` | `true` |
| `navigator.plugins.length` | `3` (fake) | `5` (the browser's own) |
| `window.chrome.runtime` | `{}` (fake) | the real object: `connect`/`sendMessage` present, `id` absent as for any web page |
| main-world read marker in the HTML | present (with the driver's stack) | absent |
| console trap fires | no | no |

The console trap is the interesting one: it is the cheapest page-side detector of a CDP client that
serialises console arguments, and it does **not** fire against this driver — so the `Runtime.enable`
gap below is real but not demonstrated by this probe. It is measured, not assumed away.

## What this does not do

- **CAPTCHA solving.** There is no solver, no AI-vision challenge pass, and no automated checkbox
  gesture. `mode=stealth` may get past a passive bot wall; it cannot answer a challenge that requires
  a human.
- **The driver still sends `Runtime.enable` on attach.** This build disables the domain before the
  document runs and never evaluates in the main world, so the window in which a page could observe a
  listener is closed — but the command itself is still sent, because it is hard-wired in
  `chromiumoxide`'s frame initialisation. Removing it needs a patched driver or a hand-written CDP
  client.
- **The init script still runs in the main world.** It has to: its whole job is to change what the
  page sees. What it installs is a coherent descriptor set, not a wrapper the page can detect by
  calling something the wrapper forgot to forward.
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
| the init script patches the prototypes, never the instances, and does not fabricate plugins or `chrome.runtime` | `stealth::tests::the_init_script_patches_the_prototypes_not_the_instances` |
| the client hints are derived from the UA that was set | `stealth::tests::the_client_hints_follow_the_user_agent_that_was_set` |
| `screen` and the viewport are one value | `stealth::tests::the_screen_and_the_viewport_are_the_same_size` |
| the automation flag is cleared, not set | `stealth::tests::the_automation_flag_is_cleared_not_enabled` |
| no launch ever passes `--enable-automation`, and the language agrees with the UA | `browser::session::tests::the_launch_never_advertises_automation` |
| nothing in the crate evaluates in the main world | `browser::world::tests::nothing_in_this_crate_evaluates_in_the_main_world` |
| a missing world context is recognised and retried | `browser::world::tests::a_missing_context_is_recognised_in_the_shapes_cdp_uses` |
| the session extension is inert and lists `<all_urls>` | `stealth::tests::the_session_extension_is_a_valid_inert_manifest` |
| a hardened page reports `webdriver === false`, no own properties on `navigator`, coherent UA-CH, matching screen/viewport, focus, a real `chrome.runtime`, and no main-world read marker | `tests/stealth_probes.rs::a_hardened_session_presents_a_coherent_fingerprint` (ignored: needs a browser) |
| a software renderer is recognised | `stealth::tests::a_software_renderer_is_recognised` |
| a real hardened page reports `webdriver === false`, no own properties on `navigator`, a non-headless UA and the host platform | `tests/browser_actions.rs::a_stealth_session_does_not_advertise_automation` (ignored: needs a browser) |
