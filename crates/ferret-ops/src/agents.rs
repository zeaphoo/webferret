//! Which MCP clients have this program wired into them.
//!
//! `status` and `verify` both want one row per known client. The question a caller actually has is
//! "why can't my agent see the tools", and the answer is either "it's wired" or "here is the file to
//! add it to". This build has no `init`, so it never writes those files; it reports what it finds.
//! `docs/spec/agents.md` is the written form.

use std::path::{Path, PathBuf};

/// One client's wiring state.
///
/// `displayName` is camel case on the wire and `path` is not renamed: the reference's bag mixes
/// conventions in one object, and a port that "tidied" them would break a caller's parser while
/// looking more consistent.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedAgent {
    pub id: String,
    pub display_name: String,
    pub configured: bool,
    pub path: String,
}

/// Where a client keeps its configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Location {
    /// Nothing readable: the client keeps servers in its own state, and the row says so.
    External,
    /// A path relative to the home directory.
    Home(&'static str),
    /// VS Code's user directory, which is platform-dependent and has no single relative path.
    VsCodeUserDir,
}

/// How a configuration file is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Json,
    Toml,
}

/// One client: where its file is, and where the server entry lives inside it.
struct Spec {
    id: &'static str,
    display_name: &'static str,
    location: Location,
    format: Format,
    key_path: &'static [&'static str],
}

/// The clients, their files and their key paths. The key paths genuinely differ — VS Code uses
/// `servers`, Zed `context_servers`, OpenCode `mcp` — so they are data in one table rather than
/// branches in code.
const SPECS: &[Spec] = &[
    // Not probed: it keeps MCP servers in its own state, and deferring to `claude mcp list` is the
    // honest answer rather than reading a file that may not be the source of truth.
    Spec {
        id: "claude-code",
        display_name: "Claude Code",
        location: Location::External,
        format: Format::Json,
        key_path: &[],
    },
    Spec {
        id: "cursor",
        display_name: "Cursor",
        location: Location::Home(".cursor/mcp.json"),
        format: Format::Json,
        key_path: &["mcpServers", "webferret"],
    },
    Spec {
        id: "vscode",
        display_name: "VS Code",
        location: Location::VsCodeUserDir,
        format: Format::Json,
        key_path: &["servers", "webferret"],
    },
    Spec {
        id: "zed",
        display_name: "Zed",
        location: Location::Home(".config/zed/settings.json"),
        format: Format::Json,
        key_path: &["context_servers", "webferret"],
    },
    Spec {
        id: "gemini-cli",
        display_name: "Gemini CLI",
        location: Location::Home(".gemini/settings.json"),
        format: Format::Json,
        key_path: &["mcpServers", "webferret"],
    },
    Spec {
        id: "windsurf",
        display_name: "Windsurf",
        location: Location::Home(".codeium/windsurf/mcp_config.json"),
        format: Format::Json,
        key_path: &["mcpServers", "webferret"],
    },
    Spec {
        id: "opencode",
        display_name: "OpenCode",
        location: Location::Home(".config/opencode/opencode.json"),
        format: Format::Json,
        key_path: &["mcp", "webferret"],
    },
    Spec {
        id: "codex",
        display_name: "Codex",
        location: Location::Home(".codex/config.toml"),
        format: Format::Toml,
        key_path: &["mcp_servers", "webferret"],
    },
];

/// What a client that keeps no readable file reports as its `path`.
const EXTERNAL_PATH: &str = "(use `claude mcp list`)";

fn vscode_user_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Code/User")
    } else if cfg!(target_os = "windows") {
        std::env::var("APPDATA")
            .map(|appdata| PathBuf::from(appdata).join("Code/User"))
            .unwrap_or_else(|_| home.join("AppData/Roaming/Code/User"))
    } else {
        home.join(".config/Code/User")
    }
}

/// Probe every known client. `home` is passed in so a test can point at a fixture tree rather than at
/// the machine running the suite.
pub fn read_connected_agents(home: &Path) -> Vec<ConnectedAgent> {
    SPECS.iter().map(|spec| probe(spec, home)).collect()
}

fn probe(spec: &Spec, home: &Path) -> ConnectedAgent {
    let path = match spec.location {
        Location::External => {
            return ConnectedAgent {
                id: spec.id.to_string(),
                display_name: spec.display_name.to_string(),
                configured: false,
                path: EXTERNAL_PATH.to_string(),
            };
        }
        Location::Home(relative) => home.join(relative),
        Location::VsCodeUserDir => vscode_user_dir(home).join("mcp.json"),
    };
    ConnectedAgent {
        id: spec.id.to_string(),
        display_name: spec.display_name.to_string(),
        // An unreadable or unparseable file is unwired rather than an error: a missing file is the
        // normal case, and a comment in a JSON file is a real thing people do.
        configured: std::fs::read_to_string(&path)
            .map(|raw| has_entry(spec.format, &raw, spec.key_path))
            .unwrap_or(false),
        path: path.display().to_string(),
    }
}

/// Is there something under the key path?
///
/// Exactly one thing is claimed: the key exists. Not that the command is right, not that the client
/// will accept the file. A doctor that claimed more than it checked would be worse than one that
/// claims less.
fn has_entry(format: Format, raw: &str, key_path: &[&str]) -> bool {
    match format {
        Format::Json => serde_json::from_str::<serde_json::Value>(raw)
            .is_ok_and(|root| present_in_json(&root, key_path)),
        Format::Toml => {
            toml::from_str::<toml::Value>(raw).is_ok_and(|root| present_in_toml(&root, key_path))
        }
    }
}

fn present_in_json(root: &serde_json::Value, key_path: &[&str]) -> bool {
    key_path
        .iter()
        .try_fold(root, |node, key| node.get(*key))
        .is_some()
}

/// The TOML half, without converting the document: a table lookup is a table lookup, and a converter
/// would be a second parser dialect to keep right.
fn present_in_toml(root: &toml::Value, key_path: &[&str]) -> bool {
    key_path
        .iter()
        .try_fold(root, |node, key| node.get(*key))
        .is_some()
}

/// The home directory of whoever is asking.
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("ferret-ops-agents-{name}"));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("fixture home");
        home
    }

    fn agent<'a>(agents: &'a [ConnectedAgent], id: &str) -> &'a ConnectedAgent {
        agents
            .iter()
            .find(|agent| agent.id == id)
            .unwrap_or_else(|| panic!("{id} must be reported"))
    }

    #[test]
    fn every_client_is_reported_even_when_nothing_is_wired() {
        let agents = read_connected_agents(&fixture("empty"));
        assert_eq!(agents.len(), SPECS.len());
        assert!(agents.iter().all(|agent| !agent.configured));
        assert_eq!(agent(&agents, "claude-code").path, EXTERNAL_PATH);
    }

    #[test]
    fn every_client_has_a_reported_path_or_a_reason_it_has_none() {
        let agents = read_connected_agents(&fixture("paths"));
        for agent in &agents {
            assert!(!agent.path.is_empty(), "{}", agent.id);
            if agent.id == "claude-code" {
                assert!(agent.path.contains("mcp list"));
            } else {
                assert!(Path::new(&agent.path).is_absolute(), "{}", agent.path);
            }
        }
    }

    #[test]
    fn a_json_entry_under_the_right_key_path_counts_as_wired() {
        let home = fixture("cursor");
        std::fs::create_dir_all(home.join(".cursor")).unwrap();
        std::fs::write(
            home.join(".cursor/mcp.json"),
            r#"{"mcpServers": {"webferret": {"command": "ferret", "args": ["mcp"]}}}"#,
        )
        .unwrap();
        let agents = read_connected_agents(&home);
        assert!(agent(&agents, "cursor").configured);
        // Another client's file is untouched, so it stays unwired.
        assert!(!agent(&agents, "zed").configured);
    }

    #[test]
    fn an_entry_in_the_wrong_key_path_is_not_wired() {
        let home = fixture("wrong-key");
        std::fs::create_dir_all(home.join(".cursor")).unwrap();
        // `webferret` at the top level is not where Cursor reads it from.
        std::fs::write(home.join(".cursor/mcp.json"), r#"{"webferret": {}}"#).unwrap();
        assert!(!agent(&read_connected_agents(&home), "cursor").configured);
    }

    #[test]
    fn a_toml_entry_is_read_without_a_second_parser_dialect() {
        let home = fixture("codex");
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::write(
            home.join(".codex/config.toml"),
            "[mcp_servers.webferret]\ncommand = \"ferret\"\nargs = [\"mcp\"]\n",
        )
        .unwrap();
        assert!(agent(&read_connected_agents(&home), "codex").configured);
    }

    #[test]
    fn an_unparseable_file_is_unwired_rather_than_an_error() {
        let home = fixture("broken");
        std::fs::create_dir_all(home.join(".gemini")).unwrap();
        // A comment in a JSON file is a real thing people do; the probe must survive it.
        std::fs::write(home.join(".gemini/settings.json"), "// hi\n{}").unwrap();
        assert!(!agent(&read_connected_agents(&home), "gemini-cli").configured);
    }

    #[test]
    fn an_entry_with_an_empty_object_still_counts() {
        // Something is there under the right key; saying otherwise sends the caller to edit a file
        // that already has an entry.
        let home = fixture("empty-object");
        std::fs::create_dir_all(home.join(".cursor")).unwrap();
        std::fs::write(
            home.join(".cursor/mcp.json"),
            r#"{"mcpServers": {"webferret": {}}}"#,
        )
        .unwrap();
        assert!(agent(&read_connected_agents(&home), "cursor").configured);
    }

    #[test]
    fn the_spec_table_is_the_report_order() {
        let agents = read_connected_agents(&fixture("order"));
        let ids: Vec<&str> = agents.iter().map(|agent| agent.id.as_str()).collect();
        let expected: Vec<&str> = SPECS.iter().map(|spec| spec.id).collect();
        assert_eq!(ids, expected);
    }
}
