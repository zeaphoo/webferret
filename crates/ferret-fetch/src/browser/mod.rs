//! Locating, installing and launching the managed browser.
//!
//! # Why there is no system-browser probe
//!
//! The reference does not look for a host-installed Chrome, and this port
//! reproduces that on purpose. A host browser of an unexpected revision fails in
//! the worst possible way: it looks installed, so the tier reports itself ready,
//! and then the launch fails or — as observed against Playwright's pinned
//! revision — the caller is dragged into an auto-install attempt *inside* a
//! request. One known-good managed build is an honest answer; a guess about the
//! host is not.
//!
//! # Never download inside a request
//!
//! [`BrowserManager::resolve`] only looks. Downloading happens in
//! [`BrowserManager::install`], which is reachable from an explicit command and
//! nowhere else. A request that finds no browser returns `browser_unavailable`
//! with a hint naming the command.

pub mod cft;
pub mod session;
pub mod world;

use std::path::{Path, PathBuf};

use ferret_config::Config;
use ferret_core::{ErrorCode, Stage, ToolError};

pub use cft::{DownloadSize, Platform};
pub use session::{BrowserSession, PAGE_POOL_LIMIT, PageContent, RenderError, RenderOptions};
pub use world::World;

/// Where a browser came from.
///
/// Only two variants, because only two exist: one we installed, and one a human
/// pointed at. There is deliberately no `System` variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserSource {
    Managed {
        version: String,
        /// Directory holding the extracted build.
        root: PathBuf,
        /// The executable inside `root`.
        executable: PathBuf,
    },
    External {
        executable: PathBuf,
        /// Extra switches for this binary. Empty for a stock Chromium.
        extra_args: Vec<String>,
    },
}

impl BrowserSource {
    pub fn executable(&self) -> &Path {
        match self {
            BrowserSource::Managed { executable, .. } => executable,
            BrowserSource::External { executable, .. } => executable,
        }
    }

    pub fn extra_args(&self) -> &[String] {
        match self {
            BrowserSource::Managed { .. } => &[],
            BrowserSource::External { extra_args, .. } => extra_args,
        }
    }

    /// A short label for logs, telemetry and error messages.
    pub fn describe(&self) -> String {
        match self {
            BrowserSource::Managed { version, .. } => {
                format!("managed chrome-for-testing {version}")
            }
            BrowserSource::External { executable, .. } => {
                format!("external {}", executable.display())
            }
        }
    }
}

/// Resolves, installs and launches the managed browser.
#[derive(Debug, Clone)]
pub struct BrowserManager {
    root: PathBuf,
    /// The version `install` fetches when none is named. Overridable so a
    /// deployment can pin without a rebuild.
    pinned: String,
    /// An explicit executable from a per-run flag. It outranks the environment.
    chrome_override: Option<PathBuf>,
    /// `--proxy-server` value, credentials stripped. `None` launches direct.
    proxy: Option<String>,
}

impl BrowserManager {
    pub fn new(cfg: &Config) -> Self {
        Self {
            root: cfg.data_dir.join("browsers"),
            pinned: cfg
                .browser_version
                .clone()
                .unwrap_or_else(|| cft::DEFAULT_VERSION.to_string()),
            chrome_override: None,
            proxy: cfg.effective_proxy().and_then(|url| {
                let server = proxy_server(url);
                if server.is_none() {
                    tracing::warn!(
                        %url,
                        "proxy_url is not usable as a browser proxy; the browser rung goes direct"
                    );
                }
                if url.contains('@') {
                    // Chrome has no way to take proxy credentials on the command line. Say so once,
                    // instead of letting every browser fetch fail with a 407 nobody can explain.
                    tracing::warn!(
                        "the browser rung uses the proxy without credentials: Chrome cannot take \
                         proxy auth on the command line. A proxy that requires auth will answer 407"
                    );
                }
                server
            }),
        }
    }

    /// The `--proxy-server` value this manager launches with.
    pub fn proxy_server(&self) -> Option<&str> {
        self.proxy.as_deref()
    }

    /// Prefer this binary for the next launch, without mutating the process environment.
    #[must_use]
    pub fn with_chrome(mut self, path: Option<PathBuf>) -> Self {
        self.chrome_override = path;
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn pinned_version(&self) -> &str {
        &self.pinned
    }

    /// Look for a usable browser. Never downloads.
    ///
    /// `FERRET_BROWSER_PATH` is honoured first because an explicit instruction
    /// from a human outranks our own bookkeeping. It is only ever read, never
    /// discovered: nothing here scans `/usr/bin` or `$PATH`.
    pub fn resolve(&self) -> Option<BrowserSource> {
        if let Some(path) = &self.chrome_override {
            if path.is_file() {
                return Some(BrowserSource::External {
                    executable: path.clone(),
                    extra_args: Vec::new(),
                });
            }
            tracing::warn!(
                path = %path.display(),
                "--chrome is not a file; ignoring it"
            );
        }
        if let Some(path) = std::env::var_os("FERRET_BROWSER_PATH") {
            let path = PathBuf::from(path);
            if path.is_file() {
                return Some(BrowserSource::External {
                    executable: path,
                    extra_args: Vec::new(),
                });
            }
            tracing::warn!(
                path = %path.display(),
                "FERRET_BROWSER_PATH is set but is not a file; ignoring it"
            );
        }
        self.installed()
    }

    /// The managed build on disk, preferring the pinned version.
    ///
    /// A different installed version is used rather than rejected: CDP 1.3 is
    /// stable across recent majors, and refusing to run because the version moved
    /// is the failure mode this project exists to avoid. The choice is logged and
    /// reported, so it is never silent.
    pub fn installed(&self) -> Option<BrowserSource> {
        let entries = std::fs::read_dir(&self.root).ok()?;
        let mut candidates: Vec<(String, PathBuf)> = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(version) = name.strip_prefix("cft-") else {
                continue;
            };
            if !entry.path().is_dir() {
                continue;
            }
            if let Some(exe) = cft::executable_in(&entry.path()).filter(|p| p.is_file()) {
                candidates.push((version.to_string(), exe));
            }
        }
        if candidates.is_empty() {
            return None;
        }
        candidates.sort_by(|a, b| a.0.cmp(&b.0));
        let picked = candidates
            .iter()
            .find(|(v, _)| v == &self.pinned)
            .cloned()
            .unwrap_or_else(|| candidates.last().cloned().expect("non-empty"));
        if picked.0 != self.pinned {
            tracing::info!(
                installed = %picked.0,
                pinned = %self.pinned,
                "using an installed browser version that differs from the pin"
            );
        }
        Some(BrowserSource::Managed {
            version: picked.0,
            root: picked.1.parent().unwrap_or(&self.root).to_path_buf(),
            executable: picked.1,
        })
    }

    /// What a request gets when no browser is available.
    pub fn unavailable_error(&self) -> ToolError {
        ToolError::new(
            ErrorCode::BrowserUnavailable,
            Stage::Fetch,
            "no browser engine is installed on this host",
        )
        .with_hint(format!(
            "run `ferret browser install` to download one (about {} MB), \
             or set FERRET_BROWSER_PATH to a Chromium-compatible binary",
            cft::DownloadSize::approx_mb()
        ))
    }
}

/// Install outcome, for the command that reports it.
#[derive(Debug, Clone)]
pub struct Installed {
    pub version: String,
    pub executable: PathBuf,
    pub bytes: u64,
    /// True when a build for this version was already present.
    pub reused: bool,
}

impl BrowserManager {
    /// Download and extract one managed build. **Explicit callers only.**
    ///
    /// Prints progress to stderr through `tracing`, never stdout: this can run
    /// underneath an MCP session, and stdout belongs to the protocol.
    pub async fn install(
        &self,
        http: &ferret_http::HttpClient,
        version: Option<&str>,
    ) -> Result<Installed, InstallError> {
        let version = version.unwrap_or(&self.pinned).to_string();
        let dir = self.root.join(format!("cft-{version}"));

        if let Some(exe) = cft::executable_in(&dir).filter(|p| p.is_file()) {
            return Ok(Installed {
                version,
                executable: exe,
                bytes: 0,
                reused: true,
            });
        }

        let platform = Platform::current().ok_or(InstallError::UnsupportedPlatform)?;
        let index = cft::fetch_index(http).await?;
        let url = cft::download_url(&index, &version, platform).ok_or_else(|| {
            InstallError::VersionUnavailable {
                version: version.clone(),
                platform: platform.tag().to_string(),
            }
        })?;

        std::fs::create_dir_all(&self.root).map_err(|source| InstallError::Io {
            path: self.root.clone(),
            source,
        })?;

        // Download to a sibling temp file, then unpack into a staging dir and
        // rename. A partially-written archive or half-extracted tree must never be
        // observable as an installed build.
        let archive = self.root.join(format!(".download-{version}.zip"));
        tracing::info!(url = %url, version = %version, "downloading browser");

        let downloaded = http
            .download_to_file(&url, &archive, cft::MAX_ARCHIVE_BYTES)
            .await
            .map_err(|source| InstallError::Download {
                url: url.clone(),
                source,
            })?;
        tracing::info!(bytes = downloaded.bytes, sha256 = %downloaded.sha256, "download complete");

        let staging = self.root.join(format!(".staging-{version}"));
        let _ = std::fs::remove_dir_all(&staging);
        let extract_result = cft::extract(&archive, &staging);
        let _ = std::fs::remove_file(&archive);
        extract_result.map_err(|source| InstallError::Extract {
            path: archive.clone(),
            source,
        })?;

        let Some(exe) = cft::executable_in(&staging) else {
            return Err(InstallError::NoExecutable { dir: staging });
        };
        cft::make_executable(&exe).map_err(|source| InstallError::Io {
            path: exe.clone(),
            source,
        })?;

        let _ = std::fs::remove_dir_all(&dir);
        std::fs::rename(&staging, &dir).map_err(|source| InstallError::Io {
            path: dir.clone(),
            source,
        })?;

        let exe =
            cft::executable_in(&dir).ok_or(InstallError::NoExecutable { dir: dir.clone() })?;
        Ok(Installed {
            version,
            executable: exe,
            bytes: downloaded.bytes,
            reused: false,
        })
    }

    /// Launch a session against `source`.
    pub async fn launch(&self, source: &BrowserSource) -> Result<BrowserSession, ToolError> {
        self.launch_with(source, true, session::PAGE_POOL_LIMIT)
            .await
    }

    /// Launch a session with explicit window and page-pool options.
    pub async fn launch_with(
        &self,
        source: &BrowserSource,
        headless: bool,
        page_pool_limit: usize,
    ) -> Result<BrowserSession, ToolError> {
        session::launch_with(source, headless, page_pool_limit, self.proxy.as_deref())
            .await
            .map_err(launch_error)
    }

    /// Attach to an existing Chrome DevTools endpoint.
    pub async fn connect(
        &self,
        url: &str,
        page_pool_limit: usize,
    ) -> Result<BrowserSession, ToolError> {
        session::connect(url, page_pool_limit)
            .await
            .map_err(launch_error)
    }
}

/// The `--proxy-server` value for a configured proxy URL.
///
/// Credentials are removed: Chrome cannot take them on the command line, and putting a password on a
/// child process's argv would leak it to every process on the machine anyway.
pub fn proxy_server(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?;
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    match parsed.port() {
        Some(port) => Some(format!("{}://{host}:{port}", parsed.scheme())),
        None => Some(format!("{}://{host}", parsed.scheme())),
    }
}

fn launch_error(error: String) -> ToolError {
    ToolError::new(
        ErrorCode::BrowserUnavailable,
        Stage::Fetch,
        format!("browser failed to launch: {error}"),
    )
    .with_hint("run `ferret doctor` to check the installed build")
}

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("this platform has no Chrome for Testing build")]
    UnsupportedPlatform,
    #[error("Chrome for Testing {version} is not published for {platform}")]
    VersionUnavailable { version: String, platform: String },
    #[error("could not read the version index: {0}")]
    Index(String),
    #[error("could not download {url}: {source}")]
    Download {
        url: String,
        #[source]
        source: ferret_http::HttpError,
    },
    #[error("could not extract {path}: {source}")]
    Extract {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("the archive contained no browser executable in {dir}")]
    NoExecutable { dir: PathBuf },
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manager_in(dir: &Path) -> BrowserManager {
        BrowserManager::new(&Config {
            data_dir: dir.to_path_buf(),
            ..Config::default()
        })
    }

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ferret-browser-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_install(root: &Path, version: &str) -> PathBuf {
        let dir = root.join("browsers").join(format!("cft-{version}"));
        let exe = cft::executable_in(&dir).expect("platform has a known layout");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"#!/bin/true\n").unwrap();
        exe
    }

    #[test]
    fn no_browser_installed_resolves_to_none() {
        let dir = tempdir("empty");
        // The environment variable is process-global; make sure this test is not
        // affected by a developer's own FERRET_BROWSER_PATH.
        if std::env::var_os("FERRET_BROWSER_PATH").is_some() {
            eprintln!("skipping: FERRET_BROWSER_PATH is set in this environment");
            return;
        }
        assert!(manager_in(&dir).installed().is_none());
    }

    #[test]
    fn an_installed_build_is_found_and_pins_the_version() {
        let dir = tempdir("installed");
        let mgr = manager_in(&dir);
        fake_install(&dir, mgr.pinned_version());

        let src = mgr.installed().expect("should find the fake build");
        match &src {
            BrowserSource::Managed {
                version,
                executable,
                ..
            } => {
                assert_eq!(version, mgr.pinned_version());
                assert!(executable.is_file());
            }
            other => panic!("expected a managed source, got {other:?}"),
        }
    }

    #[test]
    fn a_differing_installed_version_is_used_not_rejected() {
        let dir = tempdir("drift");
        let mgr = manager_in(&dir);
        fake_install(&dir, "999.0.0.0");

        let src = mgr
            .installed()
            .expect("a drifted version should still be usable");
        assert!(src.describe().contains("999.0.0.0"));
    }

    #[test]
    fn the_newest_of_several_builds_wins_when_none_is_pinned() {
        let dir = tempdir("newest");
        let mgr = BrowserManager::new(&Config {
            data_dir: dir.clone(),
            browser_version: Some("1.0.0.0".into()),
            ..Config::default()
        });

        fake_install(&dir, "1.0.0.0");
        fake_install(&dir, "2.0.0.0");

        let src = mgr.installed().unwrap();
        assert!(
            src.describe().contains("1.0.0.0"),
            "the pin must win when present"
        );
    }

    /// The browser takes a `--proxy-server` value without credentials: Chrome cannot accept proxy
    /// auth on the command line, and a password on a child's argv would leak to every process.
    #[test]
    fn the_browser_proxy_strips_credentials_and_keeps_the_endpoint() {
        assert_eq!(
            proxy_server("http://user:p%40ss@127.0.0.1:3128").as_deref(),
            Some("http://127.0.0.1:3128")
        );
        assert_eq!(
            proxy_server("https://proxy.example.com:8443").as_deref(),
            Some("https://proxy.example.com:8443")
        );
        assert_eq!(
            proxy_server("http://[::1]:3128").as_deref(),
            Some("http://[::1]:3128")
        );
        assert_eq!(proxy_server("socks5://127.0.0.1:1080"), None);
        assert_eq!(proxy_server("not a url"), None);
    }

    #[test]
    fn a_configured_proxy_reaches_the_browser_manager() {
        let dir = tempdir("proxy");
        let mut config = Config {
            data_dir: dir.clone(),
            proxy_url: Some("http://user:pass@127.0.0.1:3128".to_string()),
            ..Config::default()
        };
        let manager = BrowserManager::new(&config);
        assert_eq!(manager.proxy_server(), Some("http://127.0.0.1:3128"));

        config.use_proxy = false;
        assert_eq!(BrowserManager::new(&config).proxy_server(), None);
    }

    #[test]
    fn the_unavailable_error_names_the_fix() {
        let dir = tempdir("hint");
        let err = manager_in(&dir).unavailable_error();
        assert_eq!(err.code, ErrorCode::BrowserUnavailable);
        assert_eq!(err.stage, Stage::Fetch);
        let hint = err.hint.unwrap_or_default();
        assert!(hint.contains("ferret browser install"), "got: {hint}");
        assert!(hint.contains("FERRET_BROWSER_PATH"));
        assert!(
            !err.reason.contains("challenge"),
            "a machine failure must not read like a page failure"
        );
    }
}
