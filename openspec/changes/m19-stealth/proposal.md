# Proposal — m19: stealth hardening

## Why

`mode=stealth` was refused: the managed browser had no fingerprint hardening, and a "stealth" label
over an ordinary headless Chrome would be a claim the code could not keep. Meanwhile the rest of the
browser interaction surface (actions, screenshots, sessions) shipped, and the reference hardens the
browser tier on the anti-bot path.

Hardening is now implemented, so the refusal becomes a real mode: a coherent desktop-Chrome
fingerprint, with the layers that are *not* covered named in the spec.

## What Changes

- `FERRET_STEALTH=off|auto|on` (default `auto`): harden only a challenge escalation, or always.
- `FERRET_STEALTH_TIMEZONE` (default `America/New_York`).
- `mode=stealth`: static HTTP first, escalate into the hardened session on thin content or a
  challenge shell; bypass the cached read.
- Launch: automation flag off, window/lang, ANGLE GPU path, `--disable-gpu` removed for the hardened
  session.
- Per-page overrides: UA with the headless token removed, host platform token, `en-US` locale, the
  configured timezone; an init script that fills the headless gaps; a post-render WebGL check that
  logs a residual software renderer.
- MCP/CLI stop refusing `mode=stealth`.

## What is NOT covered

- **CAPTCHA solving** (autoPass, AI vision, human solve): no solver exists.
- **Driver-level CDP patching** (the `patchright` option): the largest remaining tell, named.
- **WebGL/Canvas string spoofing**: enabling the real GPU path is preferred; spoofing de-coheres.
- **Human-like interaction**, headful mode, browser-channel selection.
- **A guarantee**: a challenge can still block, and is reported as `blocked_by_challenge`.

## Accountability

- **Snapshot regression**: unchanged. No wire field is added.
- **Unit tests**: the three-mode matrix, the static-start/cache-bypass rule, UA sanitising, platform
  coherence, launch args, init-script contents, software-renderer detection.
- **Browser test**: an ignored test asserting a hardened page reports no `webdriver`, real plugins,
  a non-headless UA, and the host platform.
