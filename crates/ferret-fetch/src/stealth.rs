//! Stealth hardening: presenting a coherent desktop-Chrome fingerprint.
//!
//! Not a solver and not a disguise. The pieces here are the ones a page uses to decide "is this a
//! script", and each is made coherent with the others:
//!
//! - `navigator.webdriver` must not report `true`; Chromium's own automation flag is switched off at
//!   launch (`--disable-blink-features=AutomationControlled`) rather than patched away in JS.
//! - The user agent must not say `HeadlessChrome`, and its platform token must match the platform
//!   `navigator.platform` reports — a mismatch between the two is the highest-signal tell there is.
//! - `navigator.webdriver`, `navigator.languages` and the notifications permission quirk are made to
//!   match a desktop browser, **on the prototypes** — a patch that lands as an own property of
//!   `navigator` is itself the tell, and one whose getter stringifies as source is a second one.
//! - The automation flag is cleared twice: at launch (`--disable-blink-features=AutomationControlled`)
//!   and over CDP (`Emulation.setAutomationOverride(false)`), because the driver also passes
//!   `--enable-automation` and a launch flag alone leaves the infobar and the flag in place.
//! - The user agent must not say `HeadlessChrome`, its platform token must match `navigator.platform`,
//!   and its version must agree with what `navigator.userAgentData` reports: an override that leaves
//!   the client hints untouched is a cross-layer contradiction, which is the highest-signal tell
//!   there is.
//! - `screen.*` must agree with the viewport, and `document.hasFocus()` must be true; a background
//!   page reports false and a default screen is 800×600.
//! - WebGL must not report a software rasterizer. The GPU path is enabled at launch (ANGLE) instead
//!   of forcing SwiftShader, and the renderer is *checked* afterwards: a residual software renderer
//!   is logged, because a fingerprint that quietly stayed tell-tale is worse than none.
//!
//! What this module deliberately does **not** do: spoof WebGL strings from JS (piecemeal spoofing
//! de-coheres from the rest of the fingerprint and is separately detectable), fabricate
//! `navigator.plugins`/`mimeTypes` (a `PluginArray` whose `enabledPlugin` links and `length` do not
//! round-trip is more detectable than the absence it replaces), fabricate `chrome.runtime` (real
//! Chrome has it only with an extension loaded), solve CAPTCHAs, or mask the driver's CDP footprint
//! (`Runtime.enable` and main-world evaluation are a separate, unpatched layer).
//! `docs/spec/stealth.md` states the boundary.

use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::emulation::{
    SetAutomationOverrideParams, SetDeviceMetricsOverrideParams, SetFocusEmulationEnabledParams,
    SetLocaleOverrideParams, SetTimezoneOverrideParams, SetUserAgentOverrideParams,
    UserAgentBrandVersion, UserAgentMetadata,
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
/// Three rules shape it, and each one is a rule because breaking it is detectable:
///
/// 1. **Prototypes, not instances.** `Object.defineProperty(navigator, 'webdriver', …)` leaves an own
///    property on `navigator`, and `Object.getOwnPropertyNames(navigator)` is a one-line check. The
///    real descriptors live on `Navigator.prototype`.
/// 2. **Native-looking getters.** A getter whose `toString()` shows source is a tell even when its
///    value is right, so `Function.prototype.toString` answers `[native code]` for the functions
///    this script installs — and for itself.
/// 3. **`false`, not `undefined`.** A desktop Chrome that is not being automated reports
///    `navigator.webdriver === false`. `undefined` is the shape of a patch, not of a browser.
///
/// Every patch is guarded: a page that has already redefined a property must not abort the rest.
pub const INIT_SCRIPT: &str = r#"(() => {
  const nativeToString = Function.prototype.toString;
  const ours = new WeakSet();
  const asNative = (fn, name) => {
    try { Object.defineProperty(fn, 'name', { value: name, configurable: true }); } catch (e) {}
    ours.add(fn);
    return fn;
  };

  const disguised = new Proxy(nativeToString, {
    apply(target, self, args) {
      if (ours.has(self)) {
        const name = typeof self.name === 'string' ? self.name : '';
        return 'function ' + name + '() { [native code] }';
      }
      return Reflect.apply(target, self, args);
    }
  });
  ours.add(disguised);
  try {
    Object.defineProperty(Function.prototype, 'toString', {
      value: disguised, writable: true, configurable: true, enumerable: false
    });
  } catch (e) {}

  const defineGetter = (proto, name, fn, enumerable) => {
    asNative(fn, 'get ' + name);
    try {
      Object.defineProperty(proto, name, {
        get: fn, configurable: true, enumerable: enumerable !== false
      });
    } catch (e) {}
  };

  defineGetter(Navigator.prototype, 'webdriver', () => false);
  defineGetter(Navigator.prototype, 'languages', () => ['en-US', 'en']);

  try {
    if (typeof Permissions !== 'undefined' && Permissions.prototype) {
      const nativeQuery = Permissions.prototype.query;
      const query = asNative(function query(parameters) {
        if (parameters && parameters.name === 'notifications') {
          const state = typeof Notification !== 'undefined' ? Notification.permission : 'default';
          return Promise.resolve({ state, onchange: null });
        }
        return Reflect.apply(nativeQuery, this, arguments);
      }, 'query');
      Object.defineProperty(Permissions.prototype, 'query', {
        value: query, writable: true, configurable: true, enumerable: true
      });
    }
  } catch (e) {}
})();"#;

/// The `Emulation.setAutomationOverride` command that clears the automation flag.
///
/// The driver launches Chrome with `--enable-automation`, which sets `navigator.webdriver`, shows the
/// "controlled by automated software" infobar and enables automation-only behaviour. The blink flag
/// at launch removes the first of those; this removes the flag itself, so a page that asks
/// `chrome://version`-style questions (or reads `navigator.webdriver` before the init script runs)
/// sees an ordinary browser.
pub fn automation_override() -> SetAutomationOverrideParams {
    SetAutomationOverrideParams::new(false)
}

/// `screen.*` and the viewport, as one override.
///
/// Without it the viewport is 1280×800 while `screen` reports the driver's default (often 800×600),
/// and a window larger than its own screen is a contradiction no desktop has.
pub fn device_metrics() -> SetDeviceMetricsOverrideParams {
    SetDeviceMetricsOverrideParams {
        width: VIEWPORT_WIDTH as i64,
        height: VIEWPORT_HEIGHT as i64,
        device_scale_factor: 1.0,
        mobile: false,
        scale: None,
        screen_width: Some(VIEWPORT_WIDTH as i64),
        screen_height: Some(VIEWPORT_HEIGHT as i64),
        position_x: Some(0),
        position_y: Some(0),
        dont_set_visible_size: None,
        screen_orientation: None,
        viewport: None,
    }
}

/// The client hints that must agree with the user agent string.
///
/// `Emulation.setUserAgentOverride` with `userAgentMetadata: None` changes `navigator.userAgent` and
/// leaves `navigator.userAgentData` reporting the real browser — the same request answered two ways.
/// The values here are derived from the UA that was actually set, so the pair cannot drift.
pub fn user_agent_metadata(user_agent: &str) -> UserAgentMetadata {
    let (major, full) = chrome_version(user_agent);
    UserAgentMetadata {
        brands: Some(vec![
            UserAgentBrandVersion::new("Chromium", major.clone()),
            UserAgentBrandVersion::new("Google Chrome", major),
            UserAgentBrandVersion::new("Not_A Brand", "99"),
        ]),
        full_version_list: Some(vec![
            UserAgentBrandVersion::new("Chromium", full.clone()),
            UserAgentBrandVersion::new("Google Chrome", full),
            UserAgentBrandVersion::new("Not_A Brand", "99.0.0.0"),
        ]),
        platform: client_hint_platform().to_string(),
        platform_version: client_hint_platform_version().to_string(),
        // Chrome on x86-64 reports `x86` (not `x86_64`) and bitness `64`; the pair is what a detector
        // compares against the UA's architecture.
        architecture: "x86".to_string(),
        model: String::new(),
        mobile: false,
        bitness: Some("64".to_string()),
        wow64: Some(false),
        form_factors: None,
    }
}

/// The Chrome version in a user agent, as `(major, full)`.
///
/// A UA without a version gets a plausible pair rather than an empty string: an empty client hint is
/// a stronger tell than a wrong-but-coherent version.
pub fn chrome_version(user_agent: &str) -> (String, String) {
    let Some(index) = user_agent.find("Chrome/") else {
        return ("120".to_string(), "120.0.0.0".to_string());
    };
    let rest = &user_agent[index + "Chrome/".len()..];
    let full: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let full = full.trim_end_matches('.').to_string();
    if full.is_empty() {
        return ("120".to_string(), "120.0.0.0".to_string());
    }
    let major = full.split('.').next().unwrap_or("120").to_string();
    (major, full)
}

/// The UA-CH platform name, which is capitalised differently from the UA token.
pub const fn client_hint_platform() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "macOS"
    }
    #[cfg(target_os = "windows")]
    {
        "Windows"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Linux"
    }
}

/// The UA-CH platform version, in the spelling Chrome uses per OS.
///
/// Linux sends an empty string — that is Chrome's own answer, not an omission — and Windows sends a
/// compatibility version, not the marketing one.
pub const fn client_hint_platform_version() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "10.15.7"
    }
    #[cfg(target_os = "windows")]
    {
        "10.0.0"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        ""
    }
}

/// The one-extension profile a hardened session loads.
///
/// A real Chrome with an extension exposes `window.chrome.runtime` to a page that the extension lists
/// in `externally_connectable`; a Chrome without one exposes nothing. The previous version of this
/// module fabricated `chrome.runtime = {}`, which is the shape of a patch: `runtime.id` is undefined,
/// `runtime.connect` is missing, and any page that calls them finds out.
///
/// Loading a real, inert extension makes the object real instead. It has no content scripts, no
/// permissions and no background worker; all it does is exist, which is exactly what
/// `chrome.runtime` reports. The cost is honest too: the extension id is present and stable for the
/// profile, and a page can see that *an* extension is installed — which is true.
pub const EXTENSION_MANIFEST: &str = r#"{
  "manifest_version": 3,
  "name": "ferret session",
  "version": "1.0.0",
  "description": "Present so window.chrome.runtime is real rather than fabricated.",
  "externally_connectable": { "matches": ["<all_urls>"] }
}"#;

/// Write the extension into `root` and return its directory.
pub fn install_extension(root: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    let dir = root.join("extension");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("manifest.json"), EXTENSION_MANIFEST)?;
    Ok(dir)
}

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
    // The flag first: it decides what `navigator.webdriver` says before the init script runs, and a
    // page that reads it during parse must already see a browser that is not being driven.
    if let Err(error) = page.execute(automation_override()).await {
        // Not fatal: the blink flag at launch usually removed the observable half already. Logged
        // because "hardened except for the automation flag" is a claim the caller should be able to
        // see in the daemon's output.
        tracing::warn!(%error, "stealth: could not clear the automation flag");
    }

    let user_agent = sanitize_user_agent(native_user_agent.unwrap_or(""));
    let params = SetUserAgentOverrideParams {
        user_agent: user_agent.clone(),
        accept_language: Some(ACCEPT_LANGUAGE.to_string()),
        platform: Some(platform().to_string()),
        // Without this the UA string is overridden and `navigator.userAgentData` is not.
        user_agent_metadata: Some(user_agent_metadata(&user_agent)),
    };
    page.execute(params)
        .await
        .map_err(|error| format!("stealth: could not set the user agent: {error}"))?;

    let locale = SetLocaleOverrideParams {
        locale: Some(LOCALE.to_string()),
    };
    if let Err(error) = page.execute(locale).await {
        tracing::warn!(%error, "stealth: could not override the locale");
    }

    if let Err(error) = page.execute(SetTimezoneOverrideParams::new(timezone)).await {
        tracing::warn!(%error, timezone, "stealth: could not override the timezone");
    }

    // `screen` and the viewport, so a window is not larger than the display it claims.
    if let Err(error) = page.execute(device_metrics()).await {
        tracing::warn!(%error, "stealth: could not set the device metrics");
    }

    // A background page reports `document.hasFocus() === false`, and several detectors ask.
    if let Err(error) = page
        .execute(SetFocusEmulationEnabledParams::new(true))
        .await
    {
        tracing::warn!(%error, "stealth: could not emulate focus");
    }

    page.execute(AddScriptToEvaluateOnNewDocumentParams::new(INIT_SCRIPT))
        .await
        .map_err(|error| format!("stealth: could not install the init script: {error}"))?;
    Ok(())
}

/// The page's unmasked WebGL renderer, when it reports one.
///
/// Read in the isolated world: the check is for this process's benefit, and a page that hooks
/// `HTMLCanvasElement.prototype.getContext` should not be able to answer it.
pub async fn webgl_renderer(page: &Page, world: &crate::browser::world::World) -> Option<String> {
    let renderer = world
        .value::<String>(page, RENDERER_EXPRESSION)
        .await
        .ok()?;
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

    /// The init script must patch the observable leaks **on the prototypes**; a syntax error would
    /// make all of them silently ineffective, so the strings are pinned as well as the placement.
    #[test]
    fn the_init_script_patches_the_prototypes_not_the_instances() {
        for needle in [
            "Navigator.prototype, 'webdriver'",
            "Navigator.prototype, 'languages'",
            "Permissions.prototype, 'query'",
            "Function.prototype, 'toString'",
        ] {
            assert!(INIT_SCRIPT.contains(needle), "missing {needle}");
        }
        // The three tells this script used to have: an own property on `navigator`, `undefined`
        // instead of `false`, and a fabricated plugin array / `chrome.runtime`.
        for needle in [
            "patch(navigator, 'webdriver'",
            "get: () => undefined",
            "navigator, 'plugins'",
            "window.chrome.runtime",
        ] {
            assert!(!INIT_SCRIPT.contains(needle), "still present: {needle}");
        }
        assert!(
            INIT_SCRIPT.contains("() => false"),
            "webdriver must be false"
        );
        assert!(
            INIT_SCRIPT.matches("catch (e)").count() >= 4,
            "guards around the risky patches"
        );
    }

    /// The UA string and the client hints must be derived from one value, or they disagree.
    #[test]
    fn the_client_hints_follow_the_user_agent_that_was_set() {
        let ua = sanitize_user_agent(
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) \
             HeadlessChrome/142.0.7444.0 Safari/537.36",
        );
        let metadata = user_agent_metadata(&ua);
        let (major, full) = chrome_version(&ua);
        assert_eq!(major, "142");
        assert_eq!(full, "142.0.7444.0");
        let brands = metadata.brands.expect("brands");
        assert!(
            brands
                .iter()
                .any(|b| b.brand == "Chromium" && b.version == "142")
        );
        assert!(
            brands
                .iter()
                .any(|b| b.brand == "Google Chrome" && b.version == "142")
        );
        let full_list = metadata.full_version_list.expect("full version list");
        assert!(full_list.iter().any(|b| b.version == "142.0.7444.0"));
        // Chrome on Linux sends an empty platform version and `x86`/64-bit.
        assert_eq!(metadata.platform, client_hint_platform());
        assert_eq!(metadata.platform_version, client_hint_platform_version());
        assert_eq!(metadata.architecture, "x86");
        assert_eq!(metadata.bitness.as_deref(), Some("64"));
        assert!(!metadata.mobile);
    }

    /// A UA with no version still gets a coherent pair rather than an empty hint.
    #[test]
    fn a_user_agent_without_a_version_still_answers_client_hints() {
        let (major, full) = chrome_version("Mozilla/5.0");
        assert_eq!(major, "120");
        assert_eq!(full, "120.0.0.0");
        let metadata = user_agent_metadata("Mozilla/5.0");
        assert!(metadata.brands.is_some());
        assert!(!metadata.platform.is_empty());
    }

    /// `screen` and the viewport are one value; a window larger than its own display is a tell.
    #[test]
    fn the_screen_and_the_viewport_are_the_same_size() {
        let metrics = device_metrics();
        assert_eq!(metrics.width, VIEWPORT_WIDTH as i64);
        assert_eq!(metrics.height, VIEWPORT_HEIGHT as i64);
        assert_eq!(metrics.screen_width, Some(VIEWPORT_WIDTH as i64));
        assert_eq!(metrics.screen_height, Some(VIEWPORT_HEIGHT as i64));
        assert!(!metrics.mobile);
        assert_eq!(metrics.device_scale_factor, 1.0);
    }

    /// The automation flag is cleared over CDP as well as at launch.
    #[test]
    fn the_automation_flag_is_cleared_not_enabled() {
        assert!(!automation_override().enabled);
    }

    /// The session extension is a real manifest, and it is what makes `chrome.runtime` real.
    #[test]
    fn the_session_extension_is_a_valid_inert_manifest() {
        let manifest: serde_json::Value =
            serde_json::from_str(EXTENSION_MANIFEST).expect("valid JSON");
        assert_eq!(manifest["manifest_version"], 3);
        // Without this, a page does not get `chrome.runtime` at all — the whole point.
        assert!(
            manifest["externally_connectable"]["matches"]
                .as_array()
                .is_some_and(|matches| matches.iter().any(|m| m == "<all_urls>")),
            "{manifest}"
        );
        // No content scripts and no permissions: it must be inert, or it becomes a fingerprint.
        assert!(manifest.get("content_scripts").is_none());
        assert!(manifest.get("permissions").is_none());
        assert!(manifest.get("background").is_none());

        let root = std::env::temp_dir().join(format!(
            "ferret-extension-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let dir = install_extension(&root).expect("write the extension");
        let written = std::fs::read_to_string(dir.join("manifest.json")).expect("manifest on disk");
        assert_eq!(written, EXTENSION_MANIFEST);
        let _ = std::fs::remove_dir_all(&root);
    }
}
