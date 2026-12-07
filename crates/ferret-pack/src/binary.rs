//! A self-contained viewer: the `ferret` executable with a ZIM appended.
//!
//! The trailer records the archive length and is bracketed by a magic string at both ends, so a
//! stray copy of the magic inside the base binary cannot be mistaken for the real trailer. ELF, PE
//! and Mach-O loaders ignore trailing bytes, so the result still runs on its target OS while
//! [`embedded`] finds the archive at the tail.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use ferret_zim::{FileSource, Reader, Section, Source};

/// Trailer magic. Two copies bracket the little-endian archive length.
const TRAILER_MAGIC: &[u8; 8] = b"FERROFF1";
/// 8 magic + 8 length + 8 magic.
const TRAILER_LEN: u64 = 24;

/// Options for building a self-contained binary.
#[derive(Debug, Clone)]
pub struct BinaryOptions {
    /// Output path.
    pub out: PathBuf,
    /// Base executable. `None` uses the running executable.
    pub base: Option<PathBuf>,
}

/// Why a binary could not be assembled or read.
#[derive(Debug, thiserror::Error)]
pub enum BinaryError {
    /// The base or output could not be read or written.
    #[error("i/o error at {path}: {source}")]
    Io {
        /// The path.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
    /// The trailer is missing or inconsistent.
    #[error("not a packed ferret executable: {0}")]
    NotPacked(&'static str),
    /// The archive section could not be opened.
    #[error("could not open the embedded archive: {0}")]
    Zim(#[from] ferret_zim::Error),
}

/// Assemble `base ++ zim ++ trailer`.
#[must_use]
pub fn assemble(base: &[u8], zim: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(base.len() + zim.len() + TRAILER_LEN as usize);
    out.extend_from_slice(base);
    out.extend_from_slice(zim);
    out.extend_from_slice(TRAILER_MAGIC);
    out.extend_from_slice(&(zim.len() as u64).to_le_bytes());
    out.extend_from_slice(TRAILER_MAGIC);
    out
}

/// Write a self-contained viewer and mark it executable.
pub fn build(zim: &[u8], options: &BinaryOptions) -> Result<u64, BinaryError> {
    let base_path = match &options.base {
        Some(path) => path.clone(),
        None => std::env::current_exe().map_err(|source| BinaryError::Io {
            path: PathBuf::from("<current executable>"),
            source,
        })?,
    };
    let base = std::fs::read(&base_path).map_err(|source| BinaryError::Io {
        path: base_path.clone(),
        source,
    })?;
    let bytes = assemble(&base, zim);

    let parent = options
        .out
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Err(BinaryError::Io {
            path: options.out.clone(),
            source: std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "the destination directory does not exist",
            ),
        });
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|source| BinaryError::Io {
        path: options.out.clone(),
        source,
    })?;
    temp.write_all(&bytes).map_err(|source| BinaryError::Io {
        path: options.out.clone(),
        source,
    })?;
    temp.as_file()
        .sync_all()
        .map_err(|source| BinaryError::Io {
            path: options.out.clone(),
            source,
        })?;
    if options.out.exists() {
        std::fs::remove_file(&options.out).map_err(|source| BinaryError::Io {
            path: options.out.clone(),
            source,
        })?;
    }
    temp.persist(&options.out)
        .map_err(|error| BinaryError::Io {
            path: options.out.clone(),
            source: error.error,
        })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&options.out, std::fs::Permissions::from_mode(0o755));
    }
    Ok(bytes.len() as u64)
}

/// Whether `path` looks like a Windows PE image. Used only to name the output; the bytes are copied
/// unchanged and the target loader ignores the trailer.
#[must_use]
pub fn is_pe_image(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic).is_ok() && &magic == b"MZ"
}

/// Append the `.exe` suffix a Windows viewer needs, unless it already has one.
#[must_use]
pub fn with_exe_suffix(path: PathBuf) -> PathBuf {
    if path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
    {
        return path;
    }
    let mut name = path.as_os_str().to_os_string();
    name.push(".exe");
    PathBuf::from(name)
}

/// Inspect the running executable for an appended archive.
#[must_use]
pub fn embedded() -> Option<Reader<Section<FileSource>>> {
    let exe = std::env::current_exe().ok()?;
    embedded_from(&exe).ok()
}

/// Inspect `path` for an appended archive. Useful in tests and for a viewer that was copied.
pub fn embedded_from(path: &Path) -> Result<Reader<Section<FileSource>>, BinaryError> {
    let source = FileSource::open(path).map_err(BinaryError::Zim)?;
    let size = source.len();
    if size < TRAILER_LEN {
        return Err(BinaryError::NotPacked(
            "the file is shorter than the trailer",
        ));
    }

    let mut trailer = [0u8; TRAILER_LEN as usize];
    source
        .read_at(&mut trailer, size - TRAILER_LEN)
        .map_err(|source| BinaryError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    if &trailer[..8] != TRAILER_MAGIC || &trailer[16..] != TRAILER_MAGIC {
        return Err(BinaryError::NotPacked("the magic trailer is absent"));
    }
    let length = u64::from_le_bytes(trailer[8..16].try_into().expect("eight bytes"));
    if length == 0 {
        return Err(BinaryError::NotPacked("the archive length is zero"));
    }
    let start = size
        .checked_sub(TRAILER_LEN)
        .and_then(|end| end.checked_sub(length))
        .ok_or(BinaryError::NotPacked(
            "the archive length is outside the file",
        ))?;
    let section = Section::new(std::sync::Arc::new(source), start, length)?;
    Ok(Reader::new(section)?)
}

/// Read the last `length` bytes of a file, for diagnostics and tests.
pub fn read_tail(path: &Path, length: u64) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let skip = size.saturating_sub(length);
    file.seek(SeekFrom::Start(skip))?;
    let mut out = Vec::new();
    file.read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_zim::{Writer, ns};

    fn zim() -> Vec<u8> {
        let mut writer = Writer::new();
        writer.add_content(
            ns::CONTENT,
            "index.html",
            "Home",
            "text/html",
            b"<h1>home</h1>".to_vec(),
        );
        writer.set_main_page(ns::CONTENT, "index.html");
        writer.to_bytes().expect("write")
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "ferret-binary-{name}-{}-{}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ))
    }

    #[test]
    fn a_windows_image_gets_one_exe_suffix() {
        let path = PathBuf::from("site");
        assert_eq!(with_exe_suffix(path), PathBuf::from("site.exe"));
        assert_eq!(
            with_exe_suffix(PathBuf::from("site.EXE")),
            PathBuf::from("site.EXE")
        );
    }

    #[test]
    fn an_archive_can_be_found_at_the_tail() {
        let path = temp_path("read");
        let bytes = assemble(b"base-executable", &zim());
        std::fs::write(&path, &bytes).expect("write");
        let reader = embedded_from(&path).expect("embedded");
        assert_eq!(reader.count(), 1);
        assert_eq!(
            reader.main_page_ref(),
            Some((ns::CONTENT, "index.html".to_string()))
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_plain_executable_is_not_packed() {
        let path = temp_path("plain");
        std::fs::write(&path, b"just an executable").expect("write");
        assert!(matches!(
            embedded_from(&path),
            Err(BinaryError::NotPacked(_))
        ));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_zero_length_archive_is_refused() {
        let path = temp_path("zero");
        let mut bytes = b"base".to_vec();
        bytes.extend_from_slice(TRAILER_MAGIC);
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes.extend_from_slice(TRAILER_MAGIC);
        std::fs::write(&path, bytes).expect("write");
        assert!(matches!(
            embedded_from(&path),
            Err(BinaryError::NotPacked(_))
        ));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_trailer_inside_the_base_is_not_mistaken_for_the_real_one() {
        let path = temp_path("prefix");
        let mut base = TRAILER_MAGIC.to_vec();
        base.extend_from_slice(&123u64.to_le_bytes());
        base.extend_from_slice(TRAILER_MAGIC);
        base.extend_from_slice(b"base body");
        let bytes = assemble(&base, &zim());
        std::fs::write(&path, bytes).expect("write");
        assert!(embedded_from(&path).is_ok());
        let _ = std::fs::remove_file(path);
    }
}
