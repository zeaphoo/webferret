# Spec Delta — fetch/stealth

## Purpose

A fingerprint-hardened browser tier, its three modes, and the layers it does and does not cover.

## ADDED Requirements

### Requirement: Hardening follows the configured mode

`FERRET_STEALTH` SHALL accept `off`, `auto` and `on`. `off` SHALL never harden; `auto` (default)
SHALL harden only a browser fetch reached through a challenge escalation; `on` SHALL harden every
browser fetch. A request carrying `mode=stealth` SHALL harden regardless.

#### Scenario: an ordinary SPA render
- **WHEN** the mode is `auto` and the browser rung was reached because the HTTP body was a shell
- **THEN** the session is not hardened

### Requirement: `mode=stealth` reads statically first

`mode=stealth` SHALL attempt the static read, escalate into the hardened browser when the body is
thin or a challenge shell, and shall not serve a cached row.

#### Scenario: a readable page in stealth mode
- **WHEN** the static body is ordinary
- **THEN** no browser is launched

### Requirement: The fingerprint is coherent

The hardened session SHALL present a user agent without `HeadlessChrome`, a platform token matching
the host OS, `en-US` locale, the configured timezone, no `navigator.webdriver`, non-empty
`navigator.plugins`, and a `window.chrome` object.

#### Scenario: the page probes the fingerprint
- **WHEN** a hardened page reads `navigator.webdriver`, `navigator.plugins`, `window.chrome` and its UA
- **THEN** it sees a desktop browser

### Requirement: Software rendering is reported

After a hardened render, the unmasked WebGL renderer SHALL be read, and a software rasterizer
(`SwiftShader`, `llvmpipe`) SHALL be logged as a residual tell.

#### Scenario: a GPU-less host
- **WHEN** the renderer is `SwiftShader`
- **THEN** the fetch still succeeds
- **AND** a warning names the renderer

### Requirement: The boundary is stated

This build SHALL NOT claim CAPTCHA solving or driver-level CDP-leak patching; a page that requires
either SHALL fail as `blocked_by_challenge` like any other blocked page.
