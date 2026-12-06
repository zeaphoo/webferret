# Which MCP clients have this program wired into them

`status` and `verify` both report one row per known client: `{id, displayName, configured, path}`.
The question a caller actually has is "why can't my agent see the tools", and the answer is either
"it's wired" or "here is the file to add it to".

This build has no `init`, so it never writes those files. It reports what it finds.

## The clients

Eight, each with the file and the key path where a server entry belongs:

| client | file (under `$HOME` unless noted) | key path |
|---|---|---|
| Claude Code | *not read* | — |
| Cursor | `.cursor/mcp.json` | `mcpServers.webferret` |
| VS Code | *platform user dir* `/mcp.json` | `servers.webferret` |
| Zed | `.config/zed/settings.json` | `context_servers.webferret` |
| Gemini CLI | `.gemini/settings.json` | `mcpServers.webferret` |
| Windsurf | `.codeium/windsurf/mcp_config.json` | `mcpServers.webferret` |
| OpenCode | `.config/opencode/opencode.json` | `mcp.webferret` |
| Codex | `.codex/config.toml` | `mcp_servers.webferret` |

Two shapes, because two clients demand it: a JSON object with a server entry, and a TOML table for
Codex. The key paths genuinely differ — VS Code uses `servers`, Zed `context_servers`, OpenCode `mcp` —
so they are data in one table rather than branches in code.

**VS Code's file has no single relative path**: its user directory is
`Library/Application Support/Code/User` on macOS, `%APPDATA%/Code/User` on Windows, and
`.config/Code/User` elsewhere.

**Claude Code is not probed.** It keeps its MCP servers in its own state, and the honest answer is to
defer to `claude mcp list` rather than to read a file that may not be the source of truth. Its `path`
is that instruction, which is why the row says `(use \`claude mcp list\`)` in a field that otherwise
holds a path.

## What "configured" means

Exactly one thing: **the key path exists**. Not that the command is correct, not that the args are
right, not that the client will accept the file. A doctor that claimed more than it checked would be
worse than one that claims less.

Consequences that follow:

- An **unreadable** file is unwired, not an error. A missing file is the normal case — most users have
  not wired anything.
- An **unparseable** file is unwired. A comment in a JSON file is a real thing people do; the probe
  must survive it rather than crash the status screen.
- A `webferret` entry with an empty object still counts: something is there under the right key, and
  saying otherwise would send the caller to edit a file that already has an entry.

## The wire shape

`displayName` is camel case and `path` is not renamed, because that is the bag the reference reports
and a caller keys on it. Tidying the mix would break a parser while looking more consistent.

## Acceptance

| pin | means |
|---|---|
| all eight clients are reported when nothing is wired, and none is configured | the probe reports absence |
| Claude Code's row carries the `claude mcp list` instruction and no file path | it is not probed |
| a JSON entry under the right key path is configured; another client's file stays unwired | the key path, per client |
| a TOML entry is read with the same table, no second dialect | Codex |
| a file with a JSON comment is unwired, not an error | the probe's survival |
| a missing file is unwired, not an error | the normal case |
