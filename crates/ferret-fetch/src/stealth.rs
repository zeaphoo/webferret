//! Stealth hardening: presenting a coherent desktop-Chrome fingerprint.
//!
//! Not a solver and not a disguise. The pieces here are the ones a page uses to decide "is this a
//! script", and each is made coherent with the others:
//!
//! - `navigator.webdriver` must not report `true`; Chromium's own automation flag is switched off at
//!   launch (`--disable-blink-features=AutomationControlled`) rather than patched away in JS.
//! - The user agent must not say `HeadlessChrome`, and its platform token must match the platform
//!   `navigator.platform` reports — a mismatch between the two is the highest-signal tell there is.
//! - `navigator.plugins`, `navigator.languages`, `window.chrome` and the notifications permission
//!   quirk must look like a desktop browser, because a headless one reports them empty or absent.
//! - WebGL must not report a software rasterizer. The GPU path is enabled at launch (ANGLE) instead
//!   of forcing SwiftShader, and the renderer is *checked* afterwards: a residual software renderer
//!   is logged, because a fingerprint that quietly stayed tell-tale is worse than none.
//!
//! What this module deliberately does **not** do: spoof WebGL strings from JS (piecemeal spoofing
//! de-coheres from the rest of the fingerprint and is separately detectable), solve CAPTCHAs, or
//! mask the driver's CDP footprint. `docs/spec/stealth.md` states the boundary.

use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::emulation::{
    SetLocaleOverrideParams, SetTimezoneOverrideParams, SetUserAgentOverrideParams,
};
use chromiumoxide::cdp::browser_protocol::page::AddScriptToEvaluateOnNewDocumentParams;

/// Desktop viewport the stealth session presents.
pub const VIEWPORT_WIDTH: u32 = 1280;
pub const VIEWPORT_HEIGHT: u32 = 800;
/// The `Accept-Language` header and `navigator.languages`.
pub const ACCEPT_LANGUAGE: &str = "en-US,en;q=0.9";
/// ICU locale for `Emulation.setLocaleOverride`.
pub const LOCALE: &str = "en-US";
/// Timezone the session claims unless configured otherwise.
///
/// A fixed zone is a compromise either way: the host's zone is often UTC in a container, which is
/// its own signal, and a fixed foreign zone can disagree with the egress IP. This is the reference's
/// choice, and it is configurable because no single answer is right everywhere.
pub const DEFAULT_TIMEZONE: &str = "America/New_York";

/// Switches that make Chromium stop advertising automation, without breaking layout or painting.
///
/// `--use-gl=angle` + `--ignore-gpu-blocklist` route WebGL to the host's real GPU; forcing
/// SwiftShader would put the software-renderer tell back. `--disable-gpu` is deliberately absent.
pub const LAUNCH_ARGS: &[&str] = &[
    "--disable-blink-features=AutomationControlled",
    "--disable-infobars",
    "--lang=en-US",
    "--use-gl=angle",
    "--enable-webgl",
    "--ignore-gpu-blocklist",
];

/// The window size, as a switch. Separate so a test can pin the exact spelling.
pub fn window_size_arg() -> String {
    format!("--window-size={VIEWPORT_WIDTH},{VIEWPORT_HEIGHT}")
}

/// The `navigator.platform` value that matches this host's OS.
///
/// A UA whose platform token contradicts `navigator.platform` is the single most-scored
/// cross-layer inconsistency, so this is derived from the build target rather than guessed.
pub const fn platform() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "MacIntel"
    }
    #[cfg(target_os = "windows")]
    {
        "Win32"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Linux x86_64"
    }
}

/// The platform token inside a desktop Chrome user agent, for the same host.
pub const fn user_agent_platform() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Macintosh; Intel Mac OS X 10_15_7"
    }
    #[cfg(target_os = "windows")]
    {
        "Windows NT 10.0; Win64; x64"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "X11; Linux x86_64"
    }
}

/// A user agent with the headless token removed.
///
/// The build's own UA is preferred over a synthesized one — it carries the real Chrome version and
/// the real platform — and only the `HeadlessChrome` product token is replaced. An empty UA falls
/// back to a synthesized desktop string so the session never advertises nothing.
pub fn sanitize_user_agent(native: &str) -> String {
    let native = native.trim();
    if native.is_empty() {
        return format!(
            "Mozilla/5.0 ({}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
            user_agent_platform()
        );
    }
    native.replace("HeadlessChrome", "Chrome")
}

/// Does this unmasked WebGL renderer look like a software rasterizer?
///
/// Only a positive software signal counts; an unreadable renderer is not a tell.
pub fn is_software_renderer(renderer: &str) -> bool {
    let renderer = renderer.to_ascii_lowercase();
    renderer.contains("swiftshader") || renderer.contains("llvmpipe")
}

/// The page init script: the JS-observable half of the fingerprint.
///
/// Written as an IIFE with `try` around each patch, because a page may have redefined a property
/// already and a throw here would abort the rest of the patches. Nothing is spoofed that the
/// browser can answer truthfully; the patches only fill in what a headless build leaves absent.
pub const INIT_SCRIPT: &str = r#"(() => {
  const patch = (target, name, descriptor) => {
    try { Object.defineProperty(target, name, descriptor); } catch (e) {}
  };
  patch(navigator, 'webdriver', { get: () => undefined, configurable: true });
  patch(navigator, 'languages', { get: () => ['en-US', 'en'], configurable: true });
  patch(navigator, 'plugins', {
    get: () => {
      const plugins = [
        { name: 'PDF Viewer', filename: 'internal-pdf-viewer', description: 'Portable Document Format' },
        { name: 'Chrome PDF Viewer', filename: 'internal-pdf-viewer', description: 'Portable Document Format' },
        { name: 'Chromium PDF Viewer', filename: 'internal-pdf-viewer', description: 'Portable Document Format' }
      ];
      plugins.item = (index) => plugins[index] || null;
      plugins.namedItem = (name) => plugins.find((entry) => entry.name === name) || null;
      plugins.refresh = () => {};
      return plugins;
    },
    configurable: true
  });
  if (!window.chrome) {
    patch(window, 'chrome', { value: {}, configurable: true, writable: true });
  }
  try { if (!window.chrome.runtime) window.chrome.runtime = {}; } catch (e) {}
  try {
    if (navigator.permissions && navigator.permissions.query) {
      const query = navigator.permissions.query.bind(navigator.permissions);
      navigator.permissions.query = (parameters) => {
        if (parameters && parameters.name === 'notifications') {
          const state = typeof Notification !== 'undefined' ? Notification.permission : 'default';
          return Promise.resolve({ state, onchange: null });
        }
        return query(parameters);
      };
    }
  } catch (e) {}
})();"#;

/// Read the unmasked WebGL renderer, or `None` when the page cannot answer.
const RENDERER_EXPRESSION: &str = r#"(() => {
  try {
    const canvas = document.createElement('canvas');
    const gl = canvas.getContext('webgl') || canvas.getContext('experimental-webgl');
    if (!gl) return '';
    const info = gl.getExtension('WEBGL_debug_renderer_info');
    if (!info) return '';
    return String(gl.getParameter(info.UNMASKED_RENDERER_WEBGL) || '');
  } catch (e) { return ''; }
})()"#;

/// Install the fingerprint overrides on one page, before it navigates.
///
/// Order matters only in that all of it happens before `goto`: a UA override applied after the first
/// request would change only the second navigation, and the init script has to be registered before
/// the document that will run it.
pub async fn apply(
    page: &Page,
    native_user_agent: Option<&str>,
    timezone: &str,
) -> Result<(), String> {
    let user_agent = sanitize_user_agent(native_user_agent.unwrap_or(""));
    let params = SetUserAgentOverrideParams {
        user_agent,
        accept_language: Some(ACCEPT_LANGUAGE.to_string()),
        platform: Some(platform().to_string()),
        user_agent_metadata: None,
    };
    page.execute(params)
        .await
        .map_err(|error| format!("stealth: could not set the user agent: {error}"))?;

    let locale = SetLocaleOverrideParams {
        locale: Some(LOCALE.to_string()),
    };
    let _ = page.execute(locale).await;

    let _ = page.execute(SetTimezoneOverrideParams::new(timezone)).await;

    page.execute(AddScriptToEvaluateOnNewDocumentParams::new(INIT_SCRIPT))
        .await
        .map_err(|error| format!("stealth: could not install the init script: {error}"))?;
    Ok(())
}

/// The page's unmasked WebGL renderer, when it reports one.
pub async fn webgl_renderer(page: &Page) -> Option<String> {
    let value = page.evaluate(RENDERER_EXPRESSION).await.ok()?;
    let renderer = value.into_value::<String>().ok()?;
    (!renderer.trim().is_empty()).then_some(renderer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headless_token_is_the_only_thing_replaced() {
        let native = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) \
                      HeadlessChrome/142.0.7444.0 Safari/537.36";
        let sanitized = sanitize_user_agent(native);
        assert!(!sanitized.contains("HeadlessChrome"), "{sanitized}");
        assert!(sanitized.contains("Chrome/142.0.7444.0"), "{sanitized}");
        assert!(sanitized.contains("X11; Linux x86_64"), "platform kept");
        // A normal UA is untouched.
        let normal = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/142.0.0.0";
        assert_eq!(sanitize_user_agent(normal), normal);
    }

    /// An empty UA gets a desktop string rather than an empty one: advertising nothing is a tell.
    #[test]
    fn an_empty_user_agent_is_synthesized() {
        let ua = sanitize_user_agent("");
        assert!(ua.starts_with("Mozilla/5.0 ("), "{ua}");
        assert!(ua.contains("Chrome/"), "{ua}");
        assert!(!ua.contains("HeadlessChrome"));
    }

    #[test]
    fn the_platform_and_the_user_agent_agree() {
        // The pair is what a detector compares; a mismatch is the point of the test.
        let ua = sanitize_user_agent("");
        let platform = platform();
        let token = user_agent_platform();
        assert!(ua.contains(token), "UA {ua} must contain {token}");
        #[cfg(target_os = "linux")]
        assert_eq!(platform, "Linux x86_64");
        #[cfg(target_os = "macos")]
        assert_eq!(platform, "MacIntel");
        #[cfg(target_os = "windows")]
        assert_eq!(platform, "Win32");
    }

    #[test]
    fn a_software_renderer_is_recognised() {
        assert!(is_software_renderer("Google SwiftShader"));
        assert!(is_software_renderer("Mesa/X.org (llvmpipe)"));
        assert!(!is_software_renderer("ANGLE (Apple, Apple M2, Metal)"));
        assert!(!is_software_renderer(""));
    }

    #[test]
    fn the_launch_args_do_not_disable_the_gpu() {
        // Forcing SwiftShader would put the software tell back; disabling the GPU does exactly that.
        assert!(!LAUNCH_ARGS.contains(&"--disable-gpu"));
        assert!(
            LAUNCH_ARGS
                .iter()
                .any(|arg| arg.contains("AutomationControlled"))
        );
        assert_eq!(window_size_arg(), "--window-size=1280,800");
    }

    /// The init script must patch the four leaks a page checks; a syntax error would make all four
    /// silently ineffective, so the strings are pinned as well as the presence.
    #[test]
    fn the_init_script_patches_the_observable_leaks() {
        for needle in [
            "navigator, 'webdriver'",
            "navigator, 'plugins'",
            "navigator, 'languages'",
            "window, 'chrome'",
            "navigator.permissions.query",
        ] {
            assert!(INIT_SCRIPT.contains(needle), "missing {needle}");
        }
        assert!(
            INIT_SCRIPT.contains("try {"),
            "a patch must not abort the rest"
        );
        assert!(
            INIT_SCRIPT.matches("catch (e)").count() >= 3,
            "guards around the risky patches"
        );
    }
}
