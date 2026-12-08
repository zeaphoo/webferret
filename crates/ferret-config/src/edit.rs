//! Editing the config file: `ferret config --set` and `--unset`.
//!
//! The file is `<data_dir>/config.toml` (or `FERRET_CONFIG`), and it is the one place a user can put
//! a value that outlives a shell. This module is the only writer, and it is deliberately strict:
//!
//! * **the candidate file is loaded before it is written.** A file that does not parse, or that fails
//!   validation, is never left on disk — a broken config turns every later command into an error, and
//!   the user would have no way back except an editor they were trying to avoid;
//! * **a key that the file layer does not read is refused.** Typing `rerank_apibase` must not
//!   silently write a line that does nothing; the check is "reload and see whether the value took",
//!   not a hand-maintained list that can fall behind the struct;
//! * **the write is atomic and private.** A temp file in the same directory, `0600` on unix (this file
//!   may hold an API key), then a rename.
//!
//! Environment variables are *not* consulted while validating: a shell with `FERRET_PROXY_URL` set
//! should still be able to write a different `proxy_url` for the next run. The outcome says when an
//! environment variable will win anyway, so the surprise is in the output rather than in the result.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value as Json;

use crate::{Config, ConfigError};

/// What one edit did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditOutcome {
    pub path: PathBuf,
    /// False when the file already said exactly this.
    pub written: bool,
    /// Keys that now hold the requested value, in request order.
    pub changed: Vec<String>,
    /// Things the caller should know: a key that was already absent, an environment variable that
    /// overrides what was just written.
    pub notes: Vec<String>,
}

/// Apply `sets` (`key=value`) and `unsets` (`key`) to the file at `path`.
///
/// `env` is used only to report overrides; validation runs without it.
pub fn edit(
    path: &Path,
    sets: &[(String, String)],
    unsets: &[String],
    env: &BTreeMap<String, String>,
) -> Result<EditOutcome, ConfigError> {
    let existing = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(source) => {
            return Err(ConfigError::Unreadable {
                path: path.to_path_buf(),
                source,
            });
        }
    };

    let mut table: toml::Table = if existing.trim().is_empty() {
        toml::Table::new()
    } else {
        toml::from_str(&existing).map_err(|error| ConfigError::Invalid {
            path: path.to_path_buf(),
            message: error.to_string(),
        })?
    };

    let known = known_keys();
    let mut changed = Vec::new();
    let mut notes = Vec::new();

    for (key, raw) in sets {
        if !known.contains(key) {
            return Err(ConfigError::Invalid {
                path: path.to_path_buf(),
                message: format!(
                    "unknown config key {key:?}; `ferret config` lists the keys this build reads"
                ),
            });
        }
        table.insert(key.clone(), parse_value(raw));
        changed.push(key.clone());
    }
    for key in unsets {
        if table.remove(key).is_none() {
            notes.push(format!("{key} was not set in {}", path.display()));
        } else {
            changed.push(key.clone());
        }
    }

    let candidate = toml::to_string(&table).map_err(|error| ConfigError::Invalid {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;

    // Validate the candidate without the environment: the file must stand on its own.
    let validated = Config::load_with(&BTreeMap::new(), Some(&candidate))?;
    let effective = serde_json::to_value(&validated).unwrap_or(Json::Null);
    for (key, raw) in sets {
        let requested = serde_json::to_value(parse_value(raw)).unwrap_or(Json::Null);
        let actual = effective.get(key).cloned().unwrap_or(Json::Null);
        if actual != requested {
            return Err(ConfigError::Invalid {
                path: path.to_path_buf(),
                message: format!(
                    "the file layer does not read {key:?} (it would be written and ignored); \
                     nothing was changed"
                ),
            });
        }
        if let Some(variable) = environment_override(key, env) {
            notes.push(format!(
                "{variable} is set in this shell and overrides the file for this process"
            ));
        }
    }

    let written = candidate != existing;
    if written {
        write_private(path, &candidate)?;
    }

    Ok(EditOutcome {
        path: path.to_path_buf(),
        written,
        changed,
        notes,
    })
}

/// The keys this build reads from the file, taken from the resolved default rather than a list.
fn known_keys() -> Vec<String> {
    match serde_json::to_value(Config::default()) {
        Ok(Json::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

/// A value as TOML, falling back to a string.
///
/// `--set rerank_model=gpt-4` must mean the string `"gpt-4"`, and `--set rerank_model="gpt-4"` must
/// mean the same thing; `--set learn_routing=false` must mean the boolean.
fn parse_value(raw: &str) -> toml::Value {
    // A bare scalar is not a TOML *document*, so it is parsed as the value of one synthetic key.
    if !raw.contains('\n')
        && let Ok(table) = toml::from_str::<toml::Table>(&format!("v = {raw}"))
        && let Some(value) = table.get("v")
    {
        return value.clone();
    }
    toml::Value::String(raw.to_string())
}

/// The environment variable that would override `key`, when one is set.
fn environment_override(key: &str, env: &BTreeMap<String, String>) -> Option<String> {
    let mut candidate = String::from("FERRET_");
    for character in key.chars() {
        candidate.push(character.to_ascii_uppercase());
    }
    env.contains_key(&candidate).then_some(candidate)
}

fn write_private(path: &Path, text: &str) -> Result<(), ConfigError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|source| ConfigError::Unreadable {
        path: parent.to_path_buf(),
        source,
    })?;
    let temp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("config.toml"),
        std::process::id()
    ));
    std::fs::write(&temp, text).map_err(|source| ConfigError::Unreadable {
        path: temp.clone(),
        source,
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // A config file may hold an API key; the mode is set before the rename so the file is never
        // readable by others, not even for a moment.
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600)).map_err(
            |source| ConfigError::Unreadable {
                path: temp.clone(),
                source,
            },
        )?;
    }
    std::fs::rename(&temp, path).map_err(|source| ConfigError::Unreadable {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ferret-config-edit-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_set_writes_a_value_the_loader_reads_back() {
        let dir = tempdir("set");
        let path = dir.join("config.toml");
        let outcome = edit(
            &path,
            &[("learn_routing".to_string(), "false".to_string())],
            &[],
            &env(&[]),
        )
        .expect("edit");
        assert!(outcome.written);
        assert_eq!(outcome.changed, vec!["learn_routing".to_string()]);

        let text = std::fs::read_to_string(&path).expect("file");
        let loaded = Config::load_with(&BTreeMap::new(), Some(&text)).expect("reload");
        assert!(!loaded.learn_routing);
        assert_eq!(outcome.path, path);
    }

    #[test]
    fn a_string_value_stays_a_string() {
        let dir = tempdir("string");
        let path = dir.join("config.toml");
        edit(
            &path,
            &[("rerank_model".to_string(), "bge-reranker".to_string())],
            &[],
            &env(&[]),
        )
        .expect("edit");
        let text = std::fs::read_to_string(&path).expect("file");
        assert!(text.contains("rerank_model = \"bge-reranker\""), "{text}");
        let loaded = Config::load_with(&BTreeMap::new(), Some(&text)).expect("reload");
        assert_eq!(loaded.rerank_model, "bge-reranker");
    }

    #[test]
    fn an_unknown_key_is_refused_and_nothing_is_written() {
        let dir = tempdir("unknown");
        let path = dir.join("config.toml");
        let error = edit(
            &path,
            &[("rerank_apibase".to_string(), "x".to_string())],
            &[],
            &env(&[]),
        )
        .expect_err("unknown key");
        assert!(error.to_string().contains("unknown config key"), "{error}");
        assert!(!path.exists(), "a refused edit must not create the file");
    }

    #[test]
    fn a_value_that_fails_validation_is_refused() {
        let dir = tempdir("invalid");
        let path = dir.join("config.toml");
        let error = edit(
            &path,
            &[(
                "proxy_url".to_string(),
                "socks5://127.0.0.1:1080".to_string(),
            )],
            &[],
            &env(&[]),
        )
        .expect_err("invalid proxy");
        assert!(error.to_string().contains("proxy_url"), "{error}");
        assert!(!path.exists());
    }

    #[test]
    fn unset_removes_a_key_and_says_when_it_was_absent() {
        let dir = tempdir("unset");
        let path = dir.join("config.toml");
        std::fs::write(&path, "learn_routing = false\n").expect("seed");
        let outcome = edit(&path, &[], &["learn_routing".to_string()], &env(&[])).expect("unset");
        assert!(outcome.written);
        let text = std::fs::read_to_string(&path).expect("file");
        assert!(!text.contains("learn_routing"), "{text}");

        let again = edit(&path, &[], &["learn_routing".to_string()], &env(&[])).expect("unset");
        assert!(!again.written);
        assert!(again.notes[0].contains("was not set"), "{:?}", again.notes);
    }

    #[test]
    fn an_environment_variable_that_wins_is_reported() {
        let dir = tempdir("env");
        let path = dir.join("config.toml");
        let outcome = edit(
            &path,
            &[("learn_routing".to_string(), "false".to_string())],
            &[],
            &env(&[("FERRET_LEARN_ROUTING", "1")]),
        )
        .expect("edit");
        assert!(
            outcome
                .notes
                .iter()
                .any(|note| note.contains("FERRET_LEARN_ROUTING")),
            "{:?}",
            outcome.notes
        );
    }

    #[test]
    fn writing_the_same_value_again_touches_nothing() {
        let dir = tempdir("idempotent");
        let path = dir.join("config.toml");
        let sets = [("learn_routing".to_string(), "false".to_string())];
        edit(&path, &sets, &[], &env(&[])).expect("first");
        let second = edit(&path, &sets, &[], &env(&[])).expect("second");
        assert!(!second.written);
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir("mode");
        let path = dir.join("config.toml");
        edit(
            &path,
            &[("rerank_api_key".to_string(), "secret".to_string())],
            &[],
            &env(&[]),
        )
        .expect("edit");
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "{mode:o}");
    }
}
