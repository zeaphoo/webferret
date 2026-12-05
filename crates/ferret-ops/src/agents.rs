//! Which MCP clients have this program wired into them.
//!
//! Transcribed from the reference's `cli/tui/status-agents.ts`. It reads the same files an `init`
//! command would write — and this build has no `init`, so what it reports is "you have not wired
//! this by hand", which is exactly what a caller needs to know before asking why their agent cannot
//! see the tools.
//!
//! Two shapes, because two clients demand it: a JSON object with a tool-server entry, and a TOML
//! table for Codex. Claude Code is probed by neither — it keeps its MCP servers in its own state and
//! the reference defers to `claude mcp list` for it, which is the honest answer rather than reading
//! a file that may not be the source of truth.

use std::path::{Path, PathBuf};

/// One client's wiring state.
///
/// `displayName` is camel case on the wire and `path` is not renamed: the reference's bag mixes
/// conventions in one object, and a port that "tidied" them would break a caller's parser while
/// looking more consistent. Found by comparing the captured row's key set against this struct's.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedAgent {
    pub id: String,
    pub display_name: String,
    pub configured: bool,
    pub path: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    /// Reported, never probed.
    Cli,
    Json,
    Toml,
}

struct Spec {
    id: &'static str,
    display_name: &'static str,
    format: Format,
    /// Path under the home directory. Ignored for VS Code, which is platform-dependent.
    rel_path: &'static str,
    /// Where the server entry lives inside the file.
    key_path: &'static [&'static str],
}

const SPECS: &[Spec] = &[
    Spec {
        id: "claude-code",
        display_name: "Claude Code",
        format: Format::Cli,
        rel_path: "",
        key_path: &[],
    },
    Spec {
        id: "cursor",
        display_name: "Cursor",
        format: Format::Json,
        rel_path: ".cursor/mcp.json",
        key_path: &["mcpServers", "webferret"],
    },
    Spec {
        id: "vscode",
        display_name: "VS Code",
        format: Format::Json,
        rel_path: "",
        key_path: &["servers", "webferret"],
    },
    Spec {
        id: "zed",
        display_name: "Zed",
        format: Format::Json,
        rel_path: ".config/zed/settings.json",
        key_path: &["context_servers", "webferret"],
    },
    Spec {
        id: "gemini-cli",
        display_name: "Gemini CLI",
        format: Format::Json,
        rel_path: ".gemini/settings.json",
        key_path: &["mcpServers", "webferret"],
    },
    Spec {
        id: "windsurf",
        display_name: "Windsurf",
        format: Format::Json,
        rel_path: ".codeium/windsurf/mcp_config.json",
        key_path: &["mcpServers", "webferret"],
    },
    Spec {
        id: "opencode",
        display_name: "OpenCode",
        format: Format::Json,
        rel_path: ".config/opencode/opencode.json",
        key_path: &["mcp", "webferret"],
    },
    Spec {
        id: "codex",
        display_name: "Codex",
        format: Format::Toml,
        rel_path: ".codex/config.toml",
        key_path: &["mcp_servers", "webferret"],
    },
];

/// VS Code keeps user MCP config per platform; there is no single relative path.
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

/// Probe every known client. `home` is passed in so the test can point at a fixture tree rather
/// than at the machine running the suite.
pub fn read_connected_agents(home: &Path) -> Vec<ConnectedAgent> {
    SPECS
        .iter()
        .map(|spec| {
            let display_name = spec.display_name.to_string();
            if spec.format == Format::Cli {
                return ConnectedAgent {
                    id: spec.id.to_string(),
                    display_name,
                    configured: false,
                    path: "(use `claude mcp list`)".to_string(),
                };
            }
            let path = if spec.id == "vscode" {
                vscode_user_dir(home).join("mcp.json")
            } else {
                home.join(spec.rel_path)
            };
            let configured = match std::fs::read_to_string(&path) {
                Err(_) => false,
                Ok(raw) => match spec.format {
                    Format::Json => serde_json::from_str::<serde_json::Value>(&raw)
                        .ok()
                        .map(|v| value_at(&v, spec.key_path).is_some())
                        .unwrap_or(false),
                    Format::Toml => toml::from_str::<toml::Value>(&raw)
                        .ok()
                        .map(|v| value_at(&toml_to_json(&v), spec.key_path).is_some())
                        .unwrap_or(false),
                    Format::Cli => false,
                },
            };
            ConnectedAgent {
                id: spec.id.to_string(),
                display_name,
                configured,
                path: path.display().to_string(),
            }
        })
        .collect()
}

fn toml_to_json(value: &toml::Value) -> serde_json::Value {
    match value {
        toml::Value::String(s) => serde_json::Value::String(s.clone()),
        toml::Value::Integer(i) => serde_json::Value::Number((*i).into()),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        toml::Value::Boolean(b) => serde_json::Value::Bool(*b),
        toml::Value::Datetime(d) => serde_json::Value::String(d.to_string()),
        toml::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(toml_to_json).collect())
        }
        toml::Value::Table(table) => serde_json::Value::Object(
            table
                .iter()
                .map(|(k, v)| (k.clone(), toml_to_json(v)))
                .collect(),
        ),
    }
}

fn value_at<'a>(node: &'a serde_json::Value, path: &[&str]) -> Option<&'a serde_json::Value> {
    let mut cursor = node;
    for key in path {
        cursor = cursor.get(*key)?;
    }
    Some(cursor)
}

/// The home directory of whoever is asking.
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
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

    #[test]
    fn every_client_is_reported_even_when_nothing_is_wired() {
        let home = fixture("empty");
        let agents = read_connected_agents(&home);
        assert_eq!(agents.len(), 8);
        assert!(agents.iter().all(|a| !a.configured));
        let clause = agents.iter().find(|a| a.id == "claude-code").unwrap();
        assert_eq!(clause.path, "(use `claude mcp list`)");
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
        let cursor = agents.iter().find(|a| a.id == "cursor").unwrap();
        assert!(cursor.configured);
        // Another client's file is untouched, so it stays unwired.
        let zed = agents.iter().find(|a| a.id == "zed").unwrap();
        assert!(!zed.configured);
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
        let agents = read_connected_agents(&home);
        assert!(agents.iter().find(|a| a.id == "codex").unwrap().configured);
    }

    #[test]
    fn an_unparseable_file_is_unwired_rather_than_an_error() {
        let home = fixture("broken");
        std::fs::create_dir_all(home.join(".gemini")).unwrap();
        // A comment in a JSON file is a real thing people do; the probe must survive it.
        std::fs::write(home.join(".gemini/settings.json"), "// hi\n{}").unwrap();
        let agents = read_connected_agents(&home);
        assert!(
            !agents
                .iter()
                .find(|a| a.id == "gemini-cli")
                .unwrap()
                .configured
        );
    }
}
