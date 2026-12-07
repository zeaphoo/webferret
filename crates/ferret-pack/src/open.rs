//! `ferret open`: serve an archive or a mirror directory and show it to a person.
//!
//! The distinction from `ferret serve` is deliberate. `serve` is the REST daemon; `open` is a local
//! viewer. One command name must not mean two incompatible protocols.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ferret_zim::{Reader, Source};
use tokio::net::TcpListener;

use crate::serve::{self, archive_response, directory_response};

/// What the user pointed `open` at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A `.zim` archive.
    Archive(PathBuf),
    /// A mirror directory.
    Directory(PathBuf),
}

impl Target {
    /// Classify a path by what it is, then by its extension.
    pub fn classify(path: impl AsRef<Path>) -> Result<Self, OpenError> {
        let path = path.as_ref();
        if !path.exists() {
            return Err(OpenError::Missing(path.to_path_buf()));
        }
        if path.is_dir() {
            return Ok(Self::Directory(path.to_path_buf()));
        }
        let is_zim = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("zim"));
        if is_zim {
            return Ok(Self::Archive(path.to_path_buf()));
        }
        Err(OpenError::Neither(path.to_path_buf()))
    }
}

/// Everything that can go wrong while opening a viewer.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    /// The path does not exist.
    #[error("{0} does not exist")]
    Missing(PathBuf),
    /// The path is a file but not a ZIM archive.
    #[error("{0} is neither a mirror directory nor a .zim archive")]
    Neither(PathBuf),
    /// The archive could not be read.
    #[error("could not open {path}: {source}")]
    Archive {
        /// The archive path.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: ferret_zim::Error,
    },
    /// The listener or server failed.
    #[error("open server failed: {0}")]
    Io(#[from] std::io::Error),
}

/// Serve a ZIM that is already open, for the self-contained binary. Binds loopback, prints the URL,
/// optionally launches a browser, and serves until Ctrl-C.
pub async fn run_embedded<R>(reader: Reader<R>, open_browser: bool) -> Result<(), OpenError>
where
    R: Source + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let local = listener.local_addr()?;
    let url = serve::base_url(local);
    eprintln!("ferret open (embedded archive)");
    eprintln!("  open {url}");
    eprintln!("  press Ctrl-C to stop");
    if open_browser {
        launch_browser(&url);
    }
    let reader = Arc::new(reader);
    let handler = move |request_path: &str| archive_response(reader.as_ref(), request_path);
    tokio::select! {
        result = serve::serve(listener, handler) => result.map_err(OpenError::Io),
        _ = tokio::signal::ctrl_c() => Ok(()),
    }
}

/// Bind, print the URL, optionally launch a browser, and serve until Ctrl-C.
pub async fn run(
    target: Target,
    address: std::net::SocketAddr,
    open_browser: bool,
    reserved: &str,
) -> Result<(), OpenError> {
    let listener = TcpListener::bind(address).await?;
    let local = listener.local_addr()?;
    let url = serve::base_url(local);
    eprintln!("ferret open {}", describe(&target));
    eprintln!("  open {url}");
    eprintln!("  press Ctrl-C to stop");

    if open_browser {
        launch_browser(&url);
    }

    match target {
        Target::Archive(path) => {
            let reader = Arc::new(Reader::open(&path).map_err(|source| OpenError::Archive {
                path: path.clone(),
                source,
            })?);
            let handler = move |request_path: &str| archive_response(reader.as_ref(), request_path);
            tokio::select! {
                result = serve::serve(listener, handler) => result.map_err(OpenError::Io),
                _ = tokio::signal::ctrl_c() => Ok(()),
            }
        }
        Target::Directory(root) => {
            let root = Arc::new(root);
            let reserved = reserved.to_string();
            let handler = move |request_path: &str| {
                directory_response(root.as_ref(), &reserved, request_path)
            };
            tokio::select! {
                result = serve::serve(listener, handler) => result.map_err(OpenError::Io),
                _ = tokio::signal::ctrl_c() => Ok(()),
            }
        }
    }
}

fn describe(target: &Target) -> String {
    match target {
        Target::Archive(path) => path.display().to_string(),
        Target::Directory(path) => format!("{} (directory)", path.display()),
    }
}

fn launch_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let (program, args): (&str, Vec<&str>) = ("open", vec![url]);
    #[cfg(target_os = "windows")]
    let (program, args): (&str, Vec<&str>) = ("cmd", vec!["/C", "start", "", url]);
    #[cfg(all(unix, not(target_os = "macos")))]
    let (program, args): (&str, Vec<&str>) = ("xdg-open", vec![url]);

    match std::process::Command::new(program).args(args).spawn() {
        Ok(_) => {}
        Err(error) => tracing::warn!(program, %error, "could not launch a browser"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_is_classified_as_a_directory() {
        let root = std::env::temp_dir();
        assert_eq!(
            Target::classify(&root).expect("classify"),
            Target::Directory(root)
        );
    }

    #[test]
    fn a_zim_extension_is_classified_as_an_archive() {
        let path =
            std::env::temp_dir().join(format!("ferret-open-test-{}.zim", std::process::id()));
        std::fs::write(&path, b"x").expect("write");
        assert_eq!(
            Target::classify(&path).expect("classify"),
            Target::Archive(path.clone())
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_missing_path_is_refused() {
        let path = std::env::temp_dir().join("ferret-open-does-not-exist");
        assert!(matches!(
            Target::classify(&path),
            Err(OpenError::Missing(_))
        ));
    }

    #[test]
    fn a_non_zim_file_is_refused() {
        let path =
            std::env::temp_dir().join(format!("ferret-open-test-{}.txt", std::process::id()));
        std::fs::write(&path, b"x").expect("write");
        assert!(matches!(
            Target::classify(&path),
            Err(OpenError::Neither(_))
        ));
        let _ = std::fs::remove_file(path);
    }
}
