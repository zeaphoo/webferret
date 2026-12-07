//! Desktop bundles around a self-contained viewer.
//!
//! A packed binary already *is* the site; a bundle only changes how a file manager launches it. On
//! macOS the `.app` wrapper stops Finder opening a Terminal behind the site; on Linux an AppDir gives
//! `appimagetool` the layout it expects. Icons and the final AppImage are deliberately not here.

use std::path::{Path, PathBuf};

use image::DynamicImage;

use crate::{binary::assemble, icns, icon};

/// The platform a base executable targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// ELF.
    Linux,
    /// Mach-O, thin or fat.
    MacOs,
    /// PE.
    Windows,
}

/// Options for a desktop bundle.
#[derive(Debug, Clone)]
pub struct AppOptions {
    /// Bundle directory. Linux must end `.AppDir`; macOS must end `.app`.
    pub out: PathBuf,
    /// Base executable. `None` uses the running executable.
    pub base: Option<PathBuf>,
    /// Display name.
    pub name: String,
    /// Executable basename inside the bundle.
    pub exec_name: String,
    /// macOS `CFBundleIdentifier`.
    pub identifier: String,
    /// Version string.
    pub version: String,
    /// Optional one-line comment for the launcher.
    pub comment: Option<String>,
    /// Optional source icon.
    pub icon: Option<DynamicImage>,
}

/// Why a bundle could not be built.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// A base or output file could not be read or written.
    #[error("i/o error at {path}: {source}")]
    Io {
        /// The path.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
    /// The base executable's format could not be recognised.
    #[error(
        "could not recognise the base executable format; pass a Linux or macOS ferret as --base"
    )]
    UnknownBase,
    /// The bundle suffix did not match the target OS.
    #[error("{0} bundles must end in {1}")]
    WrongSuffix(String, &'static str),
    /// Windows needs no bundle.
    #[error("a Windows app is the .exe itself; use --format binary")]
    WindowsNeedsNoBundle,
    /// The icon could not be encoded.
    #[error("the bundle icon could not be encoded")]
    Icon,
}

/// Detect an executable's target OS from its leading bytes.
#[must_use]
pub fn detect_os(bytes: &[u8]) -> Option<Os> {
    if bytes.starts_with(b"\x7fELF") {
        return Some(Os::Linux);
    }
    if bytes.len() >= 4 {
        let magic = u32::from_be_bytes(bytes[..4].try_into().expect("four bytes"));
        let mach = matches!(
            magic,
            0xfeed_face | 0xfeed_facf | 0xcefa_edfe | 0xcffa_edfe | 0xcafe_babe | 0xbeba_feca
        );
        if mach {
            return Some(Os::MacOs);
        }
    }
    if bytes.starts_with(b"MZ") {
        return Some(Os::Windows);
    }
    None
}

/// Detect the OS of an executable on disk.
pub fn detect_os_file(path: &Path) -> Result<Os, AppError> {
    let bytes = std::fs::read(path).map_err(|source| AppError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    detect_os(&bytes).ok_or(AppError::UnknownBase)
}

/// Build a `.app` or `.AppDir` around `base ++ zim`.
pub fn build(zim: &[u8], options: &AppOptions) -> Result<u64, AppError> {
    let base_path = match &options.base {
        Some(path) => path.clone(),
        None => std::env::current_exe().map_err(|source| AppError::Io {
            path: PathBuf::from("<current executable>"),
            source,
        })?,
    };
    let base = std::fs::read(&base_path).map_err(|source| AppError::Io {
        path: base_path.clone(),
        source,
    })?;
    let os = detect_os(&base).ok_or(AppError::UnknownBase)?;
    if os == Os::Windows {
        return Err(AppError::WindowsNeedsNoBundle);
    }
    let exe = assemble(&base, zim);

    match os {
        Os::Linux => build_appdir(&exe, options),
        Os::MacOs => build_macos(&exe, options),
        Os::Windows => Err(AppError::WindowsNeedsNoBundle),
    }
}

fn build_appdir(exe: &[u8], options: &AppOptions) -> Result<u64, AppError> {
    let out = require_suffix(&options.out, ".AppDir")?;
    reset(&out)?;
    write_executable(&out.join("AppRun"), exe)?;

    let mut has_icon = false;
    if let Some(image) = &options.icon {
        let png = icon::encode_png(image, 256).ok_or(AppError::Icon)?;
        std::fs::write(out.join(format!("{}.png", options.exec_name)), &png).map_err(|source| {
            AppError::Io {
                path: out.clone(),
                source,
            }
        })?;
        std::fs::write(out.join(".DirIcon"), &png).map_err(|source| AppError::Io {
            path: out.clone(),
            source,
        })?;
        has_icon = true;
    }

    let desktop = format!(
        "[Desktop Entry]\nType=Application\nName={}\n{}Exec=AppRun\n{}{}Categories=Network;Utility;\nTerminal=false\n",
        desktop_value(&options.name),
        options
            .comment
            .as_ref()
            .map(|comment| format!("Comment={}\n", desktop_value(comment)))
            .unwrap_or_default(),
        if has_icon {
            format!("Icon={}\n", options.exec_name)
        } else {
            String::new()
        },
        ""
    );
    std::fs::write(out.join(format!("{}.desktop", options.exec_name)), desktop).map_err(
        |source| AppError::Io {
            path: out.clone(),
            source,
        },
    )?;
    Ok(exe.len() as u64)
}

fn build_macos(exe: &[u8], options: &AppOptions) -> Result<u64, AppError> {
    let out = require_suffix(&options.out, ".app")?;
    reset(&out)?;
    let contents = out.join("Contents");
    let macos = contents.join("MacOS");
    std::fs::create_dir_all(&macos).map_err(|source| AppError::Io {
        path: macos.clone(),
        source,
    })?;
    write_executable(&macos.join(&options.exec_name), exe)?;

    let mut has_icon = false;
    if let Some(image) = &options.icon {
        let resources = contents.join("Resources");
        std::fs::create_dir_all(&resources).map_err(|source| AppError::Io {
            path: resources.clone(),
            source,
        })?;
        let icns = icns::encode(image).ok_or(AppError::Icon)?;
        std::fs::write(resources.join("icon.icns"), icns).map_err(|source| AppError::Io {
            path: resources.clone(),
            source,
        })?;
        has_icon = true;
    }

    let plist = info_plist(options, has_icon);
    std::fs::write(contents.join("Info.plist"), plist).map_err(|source| AppError::Io {
        path: contents.clone(),
        source,
    })?;
    std::fs::write(contents.join("PkgInfo"), "APPL????").map_err(|source| AppError::Io {
        path: contents.clone(),
        source,
    })?;
    Ok(exe.len() as u64)
}

fn info_plist(options: &AppOptions, has_icon: bool) -> String {
    let pairs = [
        ("CFBundleName", options.name.as_str()),
        ("CFBundleDisplayName", options.name.as_str()),
        ("CFBundleExecutable", options.exec_name.as_str()),
        ("CFBundleIdentifier", options.identifier.as_str()),
        ("CFBundleInfoDictionaryVersion", "6.0"),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", options.version.as_str()),
        ("CFBundleVersion", options.version.as_str()),
        ("LSMinimumSystemVersion", "10.13"),
    ];
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n");
    out.push_str("<plist version=\"1.0\">\n<dict>\n");
    for (key, value) in pairs {
        out.push_str(&format!(
            "\t<key>{}</key>\n\t<string>{}</string>\n",
            escape(key),
            escape(value)
        ));
    }
    if has_icon {
        out.push_str("\t<key>CFBundleIconFile</key>\n\t<string>icon</string>\n");
    }
    out.push_str("\t<key>NSHighResolutionCapable</key>\n\t<true/>\n</dict>\n</plist>\n");
    out
}

fn require_suffix(path: &Path, suffix: &'static str) -> Result<PathBuf, AppError> {
    let text = path.to_string_lossy();
    if text.ends_with(suffix) {
        Ok(path.to_path_buf())
    } else {
        Err(AppError::WrongSuffix(text.into_owned(), suffix))
    }
}

fn reset(path: &Path) -> Result<(), AppError> {
    if path.exists() {
        std::fs::remove_dir_all(path).map_err(|source| AppError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    std::fs::create_dir_all(path).map_err(|source| AppError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn write_executable(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    std::fs::write(path, bytes).map_err(|source| AppError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(
            |source| AppError::Io {
                path: path.to_path_buf(),
                source,
            },
        )?;
    }
    Ok(())
}

fn desktop_value(value: &str) -> String {
    value.replace(['\n', '\r'], " ").trim().to_string()
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(suffix: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "ferret-app-{}-{}{suffix}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ))
    }

    #[test]
    fn the_base_format_is_recognised() {
        assert_eq!(detect_os(b"\x7fELFrest"), Some(Os::Linux));
        assert_eq!(detect_os(&[0xcf, 0xfa, 0xed, 0xfe, 0, 0]), Some(Os::MacOs));
        assert_eq!(detect_os(b"MZrest"), Some(Os::Windows));
        assert_eq!(detect_os(b"nonsense"), None);
    }

    #[test]
    fn an_appdir_has_an_apprun_and_a_desktop_entry() {
        let out = temp_path(".AppDir");
        let base = temp_path(".base");
        std::fs::write(&base, b"\x7fELFbase").expect("base");
        let options = AppOptions {
            out: out.clone(),
            base: Some(base.clone()),
            name: "Example".to_string(),
            exec_name: "example".to_string(),
            identifier: "com.example.example".to_string(),
            version: "1.0".to_string(),
            comment: Some("Offline example".to_string()),
            icon: None,
        };
        let bytes = build(b"ZIM", &options).expect("appdir");
        assert!(bytes > 0);
        assert!(out.join("AppRun").is_file());
        let desktop = std::fs::read_to_string(out.join("example.desktop")).expect("desktop");
        assert!(desktop.contains("Name=Example"));
        assert!(desktop.contains("Exec=AppRun"));
        assert!(desktop.contains("Terminal=false"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(out.join("AppRun"))
                .expect("mode")
                .permissions()
                .mode();
            assert_eq!(mode & 0o111, 0o111);
        }
        let _ = std::fs::remove_dir_all(out);
        let _ = std::fs::remove_file(base);
    }

    #[test]
    fn an_appdir_uses_the_supplied_icon() {
        let out = temp_path(".AppDir");
        let base = temp_path(".base");
        std::fs::write(&base, b"\x7fELFbase").expect("base");
        let icon = image::DynamicImage::ImageRgba8(image::ImageBuffer::from_pixel(
            64,
            64,
            image::Rgba([9, 9, 9, 255]),
        ));
        let options = AppOptions {
            out: out.clone(),
            base: Some(base.clone()),
            name: "Example".to_string(),
            exec_name: "example".to_string(),
            identifier: "com.example.example".to_string(),
            version: "1.0".to_string(),
            comment: None,
            icon: Some(icon),
        };
        build(b"ZIM", &options).expect("appdir");
        assert!(out.join("example.png").is_file());
        assert!(out.join(".DirIcon").is_file());
        let desktop = std::fs::read_to_string(out.join("example.desktop")).expect("desktop");
        assert!(desktop.contains("Icon=example"));
        let _ = std::fs::remove_dir_all(out);
        let _ = std::fs::remove_file(base);
    }

    #[test]
    fn a_macos_bundle_has_a_plist_and_executable() {
        let out = temp_path(".app");
        let base = temp_path(".base");
        std::fs::write(&base, [0xcf, 0xfa, 0xed, 0xfe, 0, 0, 0, 0]).expect("base");
        let options = AppOptions {
            out: out.clone(),
            base: Some(base.clone()),
            name: "Example & Co".to_string(),
            exec_name: "example".to_string(),
            identifier: "com.example.example".to_string(),
            version: "1.0".to_string(),
            comment: None,
            icon: None,
        };
        build(b"ZIM", &options).expect("app");
        let plist = std::fs::read_to_string(out.join("Contents/Info.plist")).expect("plist");
        assert!(plist.contains("<string>Example &amp; Co</string>"));
        assert!(out.join("Contents/MacOS/example").is_file());
        assert!(out.join("Contents/PkgInfo").is_file());
        let _ = std::fs::remove_dir_all(out);
        let _ = std::fs::remove_file(base);
    }

    #[test]
    fn a_wrong_suffix_is_refused() {
        let out = temp_path(".bundle");
        let base = temp_path(".base");
        std::fs::write(&base, b"\x7fELFbase").expect("base");
        let options = AppOptions {
            out,
            base: Some(base.clone()),
            name: "Example".to_string(),
            exec_name: "example".to_string(),
            identifier: "com.example.example".to_string(),
            version: "1.0".to_string(),
            comment: None,
            icon: None,
        };
        assert!(matches!(
            build(b"ZIM", &options),
            Err(AppError::WrongSuffix(_, _))
        ));
        let _ = std::fs::remove_file(base);
    }

    #[test]
    fn windows_needs_no_bundle() {
        let base = temp_path(".base");
        std::fs::write(&base, b"MZbase").expect("base");
        let options = AppOptions {
            out: temp_path(".AppDir"),
            base: Some(base.clone()),
            name: "Example".to_string(),
            exec_name: "example".to_string(),
            identifier: "com.example.example".to_string(),
            version: "1.0".to_string(),
            comment: None,
            icon: None,
        };
        assert!(matches!(
            build(b"ZIM", &options),
            Err(AppError::WindowsNeedsNoBundle)
        ));
        let _ = std::fs::remove_file(base);
    }
}
