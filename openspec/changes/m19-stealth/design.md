# Design — stealth hardening

## Coherence beats volume

A detector does not score "how many properties are spoofed"; it scores disagreements. A UA that says
`Macintosh` while `navigator.platform` says `Linux` is worse than no spoof at all. So every value
here is derived from the runtime it runs on:

- the platform token is compiled from the build target (`target_os`);
- the UA is the browser's own, with only the `HeadlessChrome` product token replaced, so the version
  stays real;
- the timezone is configurable because no fixed value is coherent with every egress.

## Launch flags, not only JS

`navigator.webdriver` is removed by Chromium's own automation switch, not by redefining the getter.
The GPU path is enabled with `--use-gl=angle` instead of forcing SwiftShader — and `--disable-gpu`,
right for a plain render, is removed for a hardened session because it is exactly what produces the
software-renderer tell.

## What is spied on, and what is left alone

The init script fills properties a headless build leaves empty (`plugins`, `window.chrome`,
`languages`, the notifications permission quirk) and nothing else. WebGL strings are **not** rewritten
from JS: a spoofed renderer string disagrees with the driver's actual capabilities, which is a tell of
its own. The real renderer is read after render and logged when it is software — a hardening that did
not take is reported rather than assumed.

## Why `auto` waits for a challenge

A hardened launch is a fresh context: extra launch cost and a fingerprint distinct from the pooled
one. An SPA shell or a caller-forced `render_js` does not need that. `auto` therefore hardens only an
escalation caused by a challenge signal, which is the only case where a bot wall was actually
encountered.

## Why `mode=stealth` starts at HTTP

The static read is what proves a wall exists. Starting at the browser would pay a launch for every
page the caller labels stealth, and would lose the cheap copy when the page is perfectly readable. The
cache is bypassed because a stored wall is not a way past one.

## Divergences, stated

- No `patchright`-style driver patch: it pins a browser revision it does not own and has no launch
  fallback. The CDP-timing leak remains, and the spec says so.
- No `--disable-features=IsolateOrigins,site-per-process`: a process-isolation downgrade with no
  measured anti-bot value.
- No CAPTCHA solving, humanize, headful, or browser channel.
