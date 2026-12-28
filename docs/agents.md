# Agents AnyCU connects

One row per agent: the file its `anycu` entry goes into and how far that was tried. The table in the code is
`crates/anycu-runtime/src/agents.rs`; the rules are in `behaviour.md`, Connecting agents.
Any other agent that can start a local MCP server works with the configuration shown in Settings → Agents.

| Agent | How it connects | How far it was tried | Documentation |
| --- | --- | --- | --- |
| Claude Code | `~/.claude.json`, through `claude mcp add`; also the approval and the hook in `~/.claude/settings.json` | Tested with a real install | https://code.claude.com/docs/en/mcp |
| Codex (and ChatGPT) | `~/.codex/config.toml`, through `codex mcp add`. The ChatGPT desktop app reads the same file | Tested with a real install (Codex) | https://learn.chatgpt.com/docs/extend/mcp |
| T3 Code | The files of the agents it runs (Claude Code, Codex, OpenCode), limited to T3 Code | Tested with a real install | `behaviour.md`, Connecting agents |
| Claude (desktop app) | `~/Library/Application Support/Claude/claude_desktop_config.json` | By its maker's documentation, 2026-12-26 | https://modelcontextprotocol.io/docs/develop/connect-local-servers |
| Grok Build (Cursor) | `~/.cursor/mcp.json`, read by the app (once called Cursor) and by the `grok` command | By its maker's documentation, 2026-12-26 | https://docs.grok.com/build/agents-window/mcp |
| OpenCode | `~/.config/opencode/opencode.json`, or `opencode.jsonc` when only that exists; in the format of version 1, which version 2 still reads | By its maker's documentation, 2026-12-26 | https://opencode.ai/docs/migrate-v1/ |
| Antigravity | `~/.gemini/config/mcp_config.json` (app and `agy`). Before: `~/.gemini/antigravity/mcp_config.json` | By its maker's documentation, 2026-12-26 | https://antigravity.google/docs/mcp |
| Gemini CLI | `~/.gemini/settings.json` | By its maker's documentation, 2026-12-26 | https://geminicli.com/docs/tools/mcp-server/ |
| Zed | `~/.config/zed/settings.json`, `context_servers` | By its maker's documentation, 2026-12-26 | https://zed.dev/docs/ai/mcp |
| VS Code (Copilot) | `~/.copilot/mcp-config.json`. Before: `~/Library/Application Support/Code/User/mcp.json`, for VS Code's own agent, which goes in February 2027 | By its maker's documentation, 2026-12-26 | https://code.visualstudio.com/docs/agents/reference/mcp-configuration |
| Devin Desktop (Windsurf) | `~/.config/devin/mcp_config.json`, read by the app and by the `devin` command. Before, and where only Windsurf is installed: `~/.codeium/windsurf/mcp_config.json` | By its maker's documentation, 2026-12-26 | https://docs.devin.ai/cli/extensibility/mcp/configuration |
| Muse Code | `~/.config/muse/settings.json`, `mcp_servers` | By its maker's documentation, 2026-12-26 | https://dev.meta.ai/docs/muse-code/extending |
| Kiro | `~/.kiro/settings/mcp.json`, read by the app and by `kiro-cli` | By its maker's documentation, 2026-12-26 | https://kiro.dev/docs/mcp/configuration/ |
| Amp | `~/.config/amp/settings.json`, `amp.mcpServers` | By its maker's documentation, 2026-12-26 | https://ampcode.com/docs/customize/mcp |
| Factory Droid | `~/.factory/mcp.json` | By its maker's documentation, 2026-12-26 | https://docs.factory.com/harness/mcp |
| Warp | `~/.warp/.mcp.json` | By its maker's documentation, 2026-12-26 | https://docs.warp.dev/agents/capabilities/mcp/ |
| Cline CLI | `~/.cline/data/settings/cline_mcp_settings.json` | By its maker's documentation, 2026-12-26 | https://docs.cline.bot/mcp/mcp-overview |

## Good to know
- Grok Build's `grok` command also reads `~/.claude.json`, so it sees AnyCU when only Claude Code is connected.
- AnyCU finds a file at its usual place only. Settings moved with `XDG_CONFIG_HOME` (Muse Code), `COPILOT_HOME`,
  `CLINE_DIR` or `CLINE_MCP_SETTINGS_PATH` are not followed.
- Muse Code's entry is `optional`: a required server that can't start would end its whole run.

## Not connected
- Goose keeps its servers in YAML (`~/.config/goose/config.yaml`), which AnyCU can't write without losing comments.
- Muse, Meta's personal agent: no page of its maker says that it can start a server on this Mac.
- Cline in an editor: its documentation names no file, only a button that opens it.
