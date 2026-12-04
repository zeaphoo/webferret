//! Chrome for Testing: the version index, platform tags, and archive extraction.
//!
//! The index is Google's public JSON, not an API we invented. Using it means the
//! browser version is a data point we read rather than a constant we hard-code and
//! forget: a `ferret browser install` with no version asks the index what "Stable"
//! means today.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// The version `install` fetches when neither the config nor the caller names one.
///
/// A literal rather than "whatever Stable is today" so that two machines running
/// the same build get the same browser. Overridable through `FERRET_BROWSER_VERSION`.
pub const DEFAULT_VERSION: &str = "158.0.8127.107";

/// The index endpoint. Public, unauthenticated, and the same source Playwright's
/// own builds come from — its chromium reports itself as "Google Chrome for
/// Testing".
pub const INDEX_URL: &str = "https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions-with-downloads.json";

/// Hard ceiling on the archive. The linux64 archive is ~198 MB; this leaves room
/// for a future major without letting an unexpected response fill the disk.
pub const MAX_ARCHIVE_BYTES: u64 = 600 * 1024 * 1024;

/// A platform the index publishes builds for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Linux64,
    LinuxArm64,
    MacX64,
    MacArm64,
    Win32,
    Win64,
}

impl Platform {
    /// The tag used by the index's `platform` field in our own diagnostics.
    ///
    /// Deliberately our own spelling, not the index's: the index uses `linux64`
    /// and `win64`, and leaking that vocabulary into error messages makes them
    /// read like URLs.
    pub fn tag(self) -> &'static str {
        match self {
            Platform::Linux64 => "linux-x64",
            Platform::LinuxArm64 => "linux-arm64",
            Platform::MacX64 => "macos-x64",
            Platform::MacArm64 => "macos-arm64",
            Platform::Win32 => "windows-x86",
            Platform::Win64 => "windows-x64",
        }
    }

    /// The index's own platform string.
    pub fn index_key(self) -> &'static str {
        match self {
            Platform::Linux64 => "linux64",
            Platform::LinuxArm64 => "linux-arm64",
            Platform::MacX64 => "mac-x64",
            Platform::MacArm64 => "mac-arm64",
            Platform::Win32 => "win32",
            Platform::Win64 => "win64",
        }
    }

    pub fn current() -> Option<Platform> {
        Platform::from_parts(std::env::consts::OS, std::env::consts::ARCH)
    }

    /// Split from `current` so the mapping is testable for every target, not just
    /// the one this build happens to run on.
    pub fn from_parts(os: &str, arch: &str) -> Option<Platform> {
        Some(match (os, arch) {
            ("linux", "x86_64") => Platform::Linux64,
            ("linux", "aarch64") => Platform::LinuxArm64,
            ("macos", "x86_64") => Platform::MacX64,
            ("macos", "aarch64") => Platform::MacArm64,
            ("windows", "x86") => Platform::Win32,
            ("windows", "x86_64") => Platform::Win64,
            _ => return None,
        })
    }

    /// The executable path relative to the extracted build root.
    fn executable_relative(self) -> &'static str {
        match self {
            Platform::Linux64 | Platform::LinuxArm64 => "chrome",
            Platform::MacX64 | Platform::MacArm64 => {
                "Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"
            }
            Platform::Win32 | Platform::Win64 => "chrome.exe",
        }
    }
}

/// Rough download size for the hint text. Not a promise; the index has no sizes.
pub struct DownloadSize;

impl DownloadSize {
    pub fn approx_mb() -> u32 {
        200
    }
}

// ---------------------------------------------------------------- index

#[derive(Debug, Deserialize)]
pub struct Index {
    pub channels: BTreeMap<String, Channel>,
}

#[derive(Debug, Deserialize)]
pub struct Channel {
    pub version: String,
    #[serde(default)]
    pub downloads: BTreeMap<String, Vec<Download>>,
}

#[derive(Debug, Deserialize)]
pub struct Download {
    pub platform: String,
    pub url: String,
}

/// Fetch and parse the index.
pub async fn fetch_index(http: &ferret_http::HttpClient) -> Result<Index, super::InstallError> {
    let response = http
        .get(INDEX_URL, &[])
        .await
        .map_err(|e| super::InstallError::Index(e.to_string()))?;
    if !response.is_success() {
        return Err(super::InstallError::Index(format!(
            "index returned HTTP {}",
            response.status
        )));
    }
    serde_json::from_str(&response.text())
        .map_err(|e| super::InstallError::Index(format!("index is not valid JSON: {e}")))
}

/// The `chrome` archive URL for one version and platform.
pub fn download_url(index: &Index, version: &str, platform: Platform) -> Option<String> {
    // Prefer the requested version wherever it appears (Stable, Beta, Dev, Canary).
    for channel in index.channels.values() {
        if channel.version != version {
            continue;
        }
        if let Some(url) = pick(channel, platform) {
            return Some(url);
        }
    }
    None
}

fn pick(channel: &Channel, platform: Platform) -> Option<String> {
    // `chrome`, not `chrome-headless-shell`: the full build with `--headless=new`
    // is the same binary as headed, which is what keeps the client identity
    // ordinary. The shell has a visibly different fingerprint.
    channel
        .downloads
        .get("chrome")?
        .iter()
        .find(|d| d.platform == platform.index_key())
        .map(|d| d.url.clone())
}

/// The Stable channel's version, for diagnostics.
pub fn stable_version(index: &Index) -> Option<&str> {
    index.channels.get("Stable").map(|c| c.version.as_str())
}

// ---------------------------------------------------------------- extraction

/// Extract a Chrome for Testing archive into `dest`.
///
/// The archive contains one top-level directory (`chrome-linux64/`, …). It is
/// stripped so `dest` itself becomes the build root, which keeps
/// [`executable_in`] a single join instead of a guess.
pub fn extract(archive: &Path, dest: &Path) -> std::io::Result<()> {
    let file = std::fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file).map_err(std::io::Error::other)?;

    let mut roots: Vec<String> = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(std::io::Error::other)?;
        let entry_name = entry.name().map_err(std::io::Error::other)?.to_string();
        if let Some(first) = entry_name.split('/').next()
            && !first.is_empty()
            && !roots.iter().any(|r| r == first)
        {
            roots.push(first.to_string());
        }
    }
    if roots.len() != 1 {
        return Err(std::io::Error::other(format!(
            "archive should contain exactly one top-level directory, found {}",
            roots.len()
        )));
    }
    let prefix = format!("{}/", roots[0]);

    std::fs::create_dir_all(dest)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(std::io::Error::other)?;
        let name = entry.name().map_err(std::io::Error::other)?.to_string();
        let Some(relative) = name.strip_prefix(&prefix) else {
            continue;
        };
        if relative.is_empty() {
            continue;
        }
        // Zip-slip guard. `Path::starts_with` is component-wise and does NOT
        // resolve `..`, so `out/../../escape` passes a naive prefix check while
        // pointing outside the destination. Reject the traversal in the entry name
        // itself, which is the only representation we control.
        if relative.starts_with('/') || relative.split('/').any(|c| c == "..") {
            return Err(std::io::Error::other(format!(
                "archive entry escapes the destination: {name}"
            )));
        }
        let target = dest.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&target)?;
        std::io::copy(&mut entry as &mut dyn Read, &mut out)?;

        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode));
        }
    }
    Ok(())
}

/// The browser executable inside an extracted build root.
pub fn executable_in(root: &Path) -> Option<PathBuf> {
    let platform = Platform::current()?;
    Some(root.join(platform.executable_relative()))
}

/// Same as [`executable_in`], for a caller that knows the platform.
pub fn executable_for(root: &Path, platform: Platform) -> PathBuf {
    root.join(platform.executable_relative())
}

/// Mark a file executable. No-op on platforms without a mode bit.
pub fn make_executable(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_mode(perms.mode() | 0o755);
        std::fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn platform_mapping_covers_every_published_target() {
        assert_eq!(
            Platform::from_parts("linux", "x86_64"),
            Some(Platform::Linux64)
        );
        assert_eq!(
            Platform::from_parts("linux", "aarch64"),
            Some(Platform::LinuxArm64)
        );
        assert_eq!(
            Platform::from_parts("macos", "aarch64"),
            Some(Platform::MacArm64)
        );
        assert_eq!(
            Platform::from_parts("macos", "x86_64"),
            Some(Platform::MacX64)
        );
        assert_eq!(
            Platform::from_parts("windows", "x86_64"),
            Some(Platform::Win64)
        );
        assert_eq!(Platform::from_parts("freebsd", "x86_64"), None);
    }

    #[test]
    fn index_keys_match_googles_spelling() {
        // These strings appear in the JSON verbatim; a typo means "no download".
        assert_eq!(Platform::Linux64.index_key(), "linux64");
        assert_eq!(Platform::LinuxArm64.index_key(), "linux-arm64");
        assert_eq!(Platform::MacX64.index_key(), "mac-x64");
        assert_eq!(Platform::MacArm64.index_key(), "mac-arm64");
        assert_eq!(Platform::Win64.index_key(), "win64");
    }

    #[test]
    fn executable_layout_is_known_per_platform() {
        let root = Path::new("/b");
        assert!(executable_for(root, Platform::Linux64).ends_with("chrome"));
        assert!(executable_for(root, Platform::Win64).ends_with("chrome.exe"));
        assert!(
            executable_for(root, Platform::MacArm64)
                .to_string_lossy()
                .contains("Google Chrome for Testing.app")
        );
    }

    fn index_fixture() -> Index {
        serde_json::from_str(
            r#"{
              "channels": {
                "Stable": {
                  "version": "158.0.8127.107",
                  "downloads": {
                    "chrome": [
                      {"platform": "linux64", "url": "https://x/linux64/chrome-linux64.zip"},
                      {"platform": "mac-arm64", "url": "https://x/mac-arm64/chrome-mac-arm64.zip"}
                    ],
                    "chrome-headless-shell": [
                      {"platform": "linux64", "url": "https://x/shell.zip"}
                    ]
                  }
                }
              }
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn the_url_is_the_full_chrome_build_not_the_headless_shell() {
        let idx = index_fixture();
        let url = download_url(&idx, "158.0.8127.107", Platform::Linux64).unwrap();
        assert_eq!(url, "https://x/linux64/chrome-linux64.zip");
        assert!(
            !url.contains("shell"),
            "the shell has a different fingerprint"
        );
    }

    #[test]
    fn an_unpublished_version_or_platform_has_no_url() {
        let idx = index_fixture();
        assert!(download_url(&idx, "1.2.3.4", Platform::Linux64).is_none());
        assert!(download_url(&idx, "158.0.8127.107", Platform::Win64).is_none());
    }

    #[test]
    fn the_stable_version_is_readable() {
        assert_eq!(stable_version(&index_fixture()), Some("158.0.8127.107"));
    }

    /// Build a one-entry zip whose only member is `chrome-linux64/chrome`.
    fn synthetic_archive(path: &Path, entry: &str, body: &[u8]) {
        let file = std::fs::File::create(path).unwrap();
        let mut w = zip::ZipWriter::new(file);
        w.start_file(entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(body).unwrap();
        w.finish().unwrap();
    }

    fn tempdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "ferret-cft-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn extraction_strips_the_top_level_directory() {
        let dir = tempdir("extract");
        let archive = dir.join("a.zip");
        synthetic_archive(&archive, "chrome-linux64/chrome", b"binary");
        let dest = dir.join("out");

        extract(&archive, &dest).unwrap();

        assert!(dest.join("chrome").is_file(), "the prefix must be stripped");
        assert_eq!(std::fs::read(dest.join("chrome")).unwrap(), b"binary");
    }

    #[test]
    fn an_archive_with_two_roots_is_rejected() {
        let dir = tempdir("two-roots");
        let archive = dir.join("a.zip");
        {
            let file = std::fs::File::create(&archive).unwrap();
            let mut w = zip::ZipWriter::new(file);
            w.start_file("one/a", zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(b"x").unwrap();
            w.start_file("two/b", zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(b"y").unwrap();
            w.finish().unwrap();
        }
        let err = extract(&archive, &dir.join("out")).unwrap_err();
        assert!(err.to_string().contains("exactly one top-level"), "{err}");
    }

    #[test]
    fn a_zip_slip_entry_is_rejected() {
        let dir = tempdir("slip");
        let archive = dir.join("a.zip");
        synthetic_archive(&archive, "chrome-linux64/../../escape", b"evil");
        let err = extract(&archive, &dir.join("out")).unwrap_err();
        assert!(
            err.to_string().contains("escapes the destination"),
            "got: {err}"
        );
    }
}
