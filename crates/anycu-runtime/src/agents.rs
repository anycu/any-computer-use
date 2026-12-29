//! Connecting agents to AnyCU: adds (or removes) an `anycu` MCP
//! server in each agent's own config. Only the `anycu` entry is touched,
//! plus, for Claude Code and Codex, the setting that lets AnyCU's tools run
//! without a second prompt in the agent (AnyCU asks the user itself) and the
//! turn-end signal (Claude Code's `Stop` hook, a wrapper around Codex's `notify`). Codex's
//! entry also gets a longer limit for one call (`tool_timeout_sec`).

pub(crate) use anycu_policy::known_signer;
use anycu_protocol::TOOL_NAMES;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize)]
pub struct AgentStatus {
    pub id: String,
    pub name: String,
    /// The agent is installed on this Mac.
    pub installed: bool,
    /// Its config has an `anycu` server of its own (for T3 Code: some agent it runs has
    /// one limited to T3 Code).
    pub connected: bool,
    /// Nothing to connect or update: the server points at this copy of AnyCU (for T3
    /// Code: every installed agent it runs has one, its own or a limited one).
    pub current: bool,
    /// Other computer-use servers that bypass AnyCU.
    pub bypass_servers: Vec<String>,
    /// T3 Code: which of its agents have AnyCU, and where. An agent whose file moved: that its
    /// entry is only in the old one.
    pub detail: Option<String>,
    /// The agent's colour, "#RRGGBB", when it is installed (`colors.rs`).
    pub color: Option<&'static str>,
    #[serde(skip)]
    entry: Option<Entry>,
}

/// An `anycu` entry found in an agent's config.
#[derive(Debug, Clone)]
struct Entry {
    command: String,
    /// Limited to T3 Code (`--only-in`): not the agent's own connection.
    limited: bool,
}

#[cfg(test)]
thread_local! {
    /// A test's own home folder, so no test touches the real agents' configs.
    static TEST_HOME: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Whether this thread has a test's own home. What is installed is then what that home holds
/// (programs in `bin`, apps in `Applications`), whatever this Mac has.
fn in_test_home() -> bool {
    #[cfg(test)]
    return TEST_HOME.with_borrow(Option::is_some);
    #[cfg(not(test))]
    false
}

pub(crate) fn home() -> PathBuf {
    #[cfg(test)]
    if let Some(h) = TEST_HOME.with_borrow(Clone::clone) {
        return h;
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// PATH from the user's login shell, so GUI-launched code finds `claude`, `codex`, node…
pub fn login_path() -> &'static str {
    static P: OnceLock<String> = OnceLock::new();
    P.get_or_init(|| {
        let out = Command::new("/bin/zsh").args(["-lc", "printf %s \"$PATH\""]).output();
        let shell = out.ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        let h = home();
        let h = h.to_string_lossy();
        format!(
            "{shell}:{h}/.local/bin:{h}/.npm-global/bin:{h}/.opencode/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
        )
    })
}

pub fn which(bin: &str) -> Option<PathBuf> {
    if in_test_home() {
        return Some(home().join("bin").join(bin)).filter(|p| p.is_file());
    }
    login_path()
        .split(':')
        .map(|d| Path::new(d).join(bin))
        .find(|p| p.is_file())
}

fn run(argv: &[&str]) -> Result<String, String> {
    #[cfg(test)]
    if let Some(r) = tests::fake_codex(argv) {
        return r;
    }
    // The agents' CLIs would edit the real configs: only the `scratch_home` test runs them.
    if cfg!(test) && std::env::var_os("US_SCRATCH_HOME").is_none() {
        return Err(format!("not run in tests: {}", argv.join(" ")));
    }
    let bin = which(argv[0]).ok_or_else(|| format!("{} is not installed", argv[0]))?;
    let out = Command::new(bin)
        .args(&argv[1..])
        .env("PATH", login_path())
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(text.trim().to_string())
    } else {
        Err(text.trim().to_string())
    }
}

/// T3 Code runs many agents (Claude, Codex, OpenCode, …). AnyCU's entry for it goes
/// into each of those agents' own config with `--only-in t3-code`: the bridge serves its
/// tools only inside a T3 Code session, so the same agent started on its own keeps its own
/// computer use and sees an empty server.
pub const T3_ID: &str = "t3-code";
const ONLY_IN: &str = "--only-in";
/// Agents T3 Code runs whose config AnyCU can write, by agent id.
const T3_PROVIDERS: &[&str] = &["claude-code", "codex", "opencode"];
/// The bridge arguments of a T3 Code entry.
const T3_ARGS: &[&str] = &[ONLY_IN, T3_ID];

/// An agent entry that serves AnyCU only inside T3 Code.
fn json_entry_t3(entry: &Value) -> bool {
    entry.to_string().contains(ONLY_IN)
}

fn t3_installed() -> bool {
    app_exists("T3 Code (Beta).app") || app_exists("T3 Code.app") || which("t3").is_some()
}

const BYPASS: &[&str] = &[
    "cua-driver",
    "computer-use",
    "computer_use",
    "peekaboo",
    "macos-automator",
    "node_repl",
];

/// How an agent stores its MCP servers in a JSON file.
#[derive(Clone, Copy)]
enum Shape {
    /// `{"mcpServers": {"anycu": {"command": …, "args": []}}}` (most agents)
    McpServers,
    /// VS Code's own agent, which Copilot replaces: `{"servers": {"anycu": {"type": "stdio", "command": …}}}`
    VsCode,
    /// Copilot: `{"mcpServers": {"anycu": {"type": "stdio", "command": …, "tools": ["*"]}}}`
    Copilot,
    /// Muse Code: `{"schema_version": 1, "mcp_servers": {"anycu": {"transport": "stdio", …}}}`
    Muse,
    /// Amp: `{"amp.mcpServers": {"anycu": {"command": …, "args": []}}}`
    Amp,
    /// OpenCode: `{"mcp": {"anycu": {"type": "local", "command": [path], "enabled": true}}}`
    OpenCode,
    /// Zed: `{"context_servers": {"anycu": {"source": "custom", "command": …, "args": []}}}`
    Zed,
}

impl Shape {
    fn key(self) -> &'static str {
        match self {
            Shape::McpServers | Shape::Copilot => "mcpServers",
            Shape::VsCode => "servers",
            Shape::Muse => "mcp_servers",
            Shape::Amp => "amp.mcpServers",
            Shape::OpenCode => "mcp",
            Shape::Zed => "context_servers",
        }
    }

    fn entry(self, mcp_path: &str) -> Value {
        self.entry_with(mcp_path, &[])
    }

    fn entry_with(self, mcp_path: &str, args: &[&str]) -> Value {
        match self {
            Shape::McpServers | Shape::Amp => json!({"command": mcp_path, "args": args}),
            Shape::Copilot => {
                json!({"type": "stdio", "command": mcp_path, "args": args, "tools": ["*"]})
            }
            // Optional: a required server that can't start ends Muse Code's whole run.
            Shape::Muse => {
                json!({"transport": "stdio", "command": mcp_path, "args": args, "mode": "optional"})
            }
            Shape::VsCode => json!({"type": "stdio", "command": mcp_path, "args": args}),
            Shape::OpenCode => {
                let mut cmd = vec![mcp_path];
                cmd.extend_from_slice(args);
                json!({"type": "local", "command": cmd, "enabled": true})
            }
            Shape::Zed => json!({"source": "custom", "command": mcp_path, "args": args, "env": {}}),
        }
    }

    /// The bridge path an existing entry points at.
    fn command_of(self, entry: &Value) -> String {
        let c = entry.get("command");
        let c = match self {
            Shape::OpenCode => c.and_then(|v| v.get(0)),
            Shape::Zed => c.and_then(|v| v.get("path").or(Some(v))),
            _ => c,
        };
        c.and_then(Value::as_str).unwrap_or_default().to_string()
    }
}

struct JsonAgent {
    id: &'static str,
    name: &'static str,
    path: PathBuf,
    shape: Shape,
    /// The file its older versions read. An entry there stays and is kept right until AnyCU is
    /// disconnected: the older agent may still be the one in use.
    old: Option<(PathBuf, Shape)>,
    installed: bool,
}

fn app_exists(name: &str) -> bool {
    (!in_test_home() && Path::new("/Applications").join(name).exists())
        || home().join("Applications").join(name).exists()
}

fn json_agents() -> Vec<JsonAgent> {
    let h = home();
    let opencode_dir = h.join(".config/opencode");
    let opencode = if opencode_dir.join("opencode.json").exists()
        || !opencode_dir.join("opencode.jsonc").exists()
    {
        opencode_dir.join("opencode.json")
    } else {
        opencode_dir.join("opencode.jsonc")
    };
    let app = |name: &str| app_exists(name);
    let cli = |name: &str| which(name).is_some();
    // Where each file comes from: docs/agents.md.
    let agent = |id, name, path: &str, shape, installed| JsonAgent {
        id,
        name,
        path: h.join(path),
        shape,
        old: None,
        installed,
    };
    let old = |path: &str, shape| Some((h.join(path), shape));
    let mcp = Shape::McpServers;
    // Windsurf before it became Devin Desktop reads only its own file.
    let devin = app("Devin.app") || cli("devin");
    let windsurf = app("Windsurf.app");
    vec![
        agent(
            "claude-desktop",
            "Claude (desktop app)",
            "Library/Application Support/Claude/claude_desktop_config.json",
            mcp,
            app("Claude.app"),
        ),
        // The app (once called Cursor) and the `grok` command both read this file.
        agent(
            "cursor",
            "Grok Build (Cursor)",
            ".cursor/mcp.json",
            mcp,
            app("Grok Build.app") || app("Cursor.app") || cli("grok") || cli("cursor-agent"),
        ),
        JsonAgent {
            path: opencode,
            ..agent(
                "opencode",
                "OpenCode",
                "",
                Shape::OpenCode,
                cli("opencode") || app("OpenCode.app"),
            )
        },
        JsonAgent {
            old: old(".gemini/antigravity/mcp_config.json", mcp),
            ..agent(
                "antigravity",
                "Antigravity",
                ".gemini/config/mcp_config.json",
                mcp,
                app("Antigravity.app") || cli("agy"),
            )
        },
        agent(
            "gemini",
            "Gemini CLI",
            ".gemini/settings.json",
            mcp,
            cli("gemini"),
        ),
        agent(
            "zed",
            "Zed",
            ".config/zed/settings.json",
            Shape::Zed,
            app("Zed.app"),
        ),
        JsonAgent {
            old: old(
                "Library/Application Support/Code/User/mcp.json",
                Shape::VsCode,
            ),
            ..agent(
                "vscode",
                "VS Code (Copilot)",
                ".copilot/mcp-config.json",
                Shape::Copilot,
                app("Visual Studio Code.app"),
            )
        },
        if windsurf && !devin {
            agent(
                "windsurf",
                "Devin Desktop (Windsurf)",
                ".codeium/windsurf/mcp_config.json",
                mcp,
                true,
            )
        } else {
            JsonAgent {
                old: old(".codeium/windsurf/mcp_config.json", mcp),
                ..agent(
                    "windsurf",
                    "Devin Desktop (Windsurf)",
                    ".config/devin/mcp_config.json",
                    mcp,
                    devin,
                )
            }
        },
        agent(
            "muse-code",
            "Muse Code",
            ".config/muse/settings.json",
            Shape::Muse,
            cli("muse"),
        ),
        agent(
            "kiro",
            "Kiro",
            ".kiro/settings/mcp.json",
            mcp,
            app("Kiro.app") || cli("kiro-cli"),
        ),
        agent(
            "amp",
            "Amp",
            ".config/amp/settings.json",
            Shape::Amp,
            cli("amp"),
        ),
        agent(
            "droid",
            "Factory Droid",
            ".factory/mcp.json",
            mcp,
            cli("droid"),
        ),
        agent("warp", "Warp", ".warp/.mcp.json", mcp, app("Warp.app")),
        agent(
            "cline",
            "Cline CLI",
            ".cline/data/settings/cline_mcp_settings.json",
            mcp,
            cli("cline"),
        ),
    ]
}

/// Reads a JSON (or JSON-with-comments) file. `None` when it can't be parsed.
fn read_json(path: &Path) -> Option<Value> {
    let d = std::fs::read_to_string(path).ok()?;
    if d.trim().is_empty() {
        return Some(json!({}));
    }
    serde_json::from_str(&d)
        .ok()
        .or_else(|| serde_json::from_str(&strip_jsonc(&d)).ok())
}

/// Removes `//` and `/* */` comments and trailing commas, outside strings.
pub(crate) fn strip_jsonc(s: &str) -> String {
    trailing_commas(&comments(s))
}

/// Copies `s`, letting `f` handle (copy, skip, or consume) each run outside strings.
fn scan(s: &str, mut f: impl FnMut(&[u8], &mut usize, &mut Vec<u8>)) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if c == b'\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 1;
            } else if c == b'"' {
                in_str = false;
            }
            i += 1;
        } else if c == b'"' {
            in_str = true;
            out.push(c);
            i += 1;
        } else {
            f(b, &mut i, &mut out);
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

fn comments(s: &str) -> String {
    scan(s, |b, i, out| {
        if b[*i] == b'/' && b.get(*i + 1) == Some(&b'/') {
            while *i < b.len() && !matches!(b[*i], b'\n' | b'\r') {
                *i += 1;
            }
        } else if b[*i] == b'/' && b.get(*i + 1) == Some(&b'*') {
            *i += 2;
            while *i + 1 < b.len() && !(b[*i] == b'*' && b[*i + 1] == b'/') {
                *i += 1;
            }
            // ("1/**/2" is no 12, and a comment that never ends no comment.)
            out.push(if *i + 1 < b.len() { b' ' } else { b'/' });
            *i = (*i + 2).min(b.len());
        } else {
            out.push(b[*i]);
            *i += 1;
        }
    })
}

fn trailing_commas(s: &str) -> String {
    scan(s, |b, i, out| {
        let c = b[*i];
        *i += 1;
        if c == b',' {
            let next = b[*i..].iter().find(|x| !x.is_ascii_whitespace());
            let last = out.iter().rfind(|x| !x.is_ascii_whitespace());
            let after_a_value = !matches!(last, None | Some(b'{' | b'[' | b',' | b':'));
            if after_a_value && matches!(next, Some(b'}') | Some(b']')) {
                return;
            }
        }
        out.push(c);
    })
}

fn servers_in(path: &Path, shape: Shape) -> Map<String, Value> {
    read_json(path)
        .and_then(|v| v.get(shape.key()).and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

fn codex_config() -> String {
    std::fs::read_to_string(home().join(".codex/config.toml")).unwrap_or_default()
}

fn json_entry(servers: &Map<String, Value>, shape: Shape) -> Option<Entry> {
    servers.get("anycu").map(|e| Entry {
        command: shape.command_of(e),
        limited: json_entry_t3(e),
    })
}

fn codex_status_entry(toml: &str) -> Option<Entry> {
    codex_entry(toml).map(|e| Entry {
        command: codex_command(toml).unwrap_or_default(),
        limited: e.contains(ONLY_IN),
    })
}

/// Status of every agent AnyCU knows how to connect.
pub fn status(mcp_path: &str) -> Vec<AgentStatus> {
    let row = |id: &str, name: &str, installed, entry: Option<Entry>, bypass_servers| {
        let own = entry.as_ref().filter(|e| !e.limited);
        AgentStatus {
            id: id.into(),
            name: name.into(),
            installed,
            connected: own.is_some(),
            current: own.is_some_and(|e| !mcp_path.is_empty() && e.command == mcp_path),
            bypass_servers,
            detail: None,
            color: None,
            entry,
        }
    };
    let bypass = |servers: &Map<String, Value>| {
        servers
            .keys()
            .filter(|k| BYPASS.contains(&k.as_str()))
            .cloned()
            .collect::<Vec<_>>()
    };

    let servers = servers_in(&home().join(".claude.json"), Shape::McpServers);
    let mut v = vec![row(
        "claude-code",
        "Claude Code",
        which("claude").is_some(),
        json_entry(&servers, Shape::McpServers),
        bypass(&servers),
    )];

    let codex = codex_config();
    v.push(row(
        "codex",
        "Codex (and ChatGPT)",
        which("codex").is_some() || app_exists("Codex.app"),
        codex_status_entry(&codex),
        BYPASS
            .iter()
            .filter(|b| {
                codex.contains(&format!("[mcp_servers.{b}]"))
                    || codex.contains(&format!("[mcp_servers.\"{b}\"]"))
            })
            .map(|s| s.to_string())
            .collect(),
    ));

    for a in json_agents() {
        let servers = servers_in(&a.path, a.shape);
        let entry = json_entry(&servers, a.shape);
        let old = a.old.filter(|_| entry.is_none());
        let old = old.and_then(|(path, shape)| json_entry(&servers_in(&path, shape), shape));
        // Only in the file of older versions: connected there, and connecting adds the new one.
        let moved = old.is_some();
        let mut row = row(a.id, a.name, a.installed, entry.or(old), bypass(&servers));
        row.current &= !moved;
        row.detail = moved.then(|| "Connected for its older versions only.".into());
        v.push(row);
    }

    let t3 = t3_status(&v, t3_installed(), mcp_path);
    v.push(t3);
    v
}

/// T3 Code's own row, from the rows of the agents it runs.
fn t3_status(all: &[AgentStatus], installed: bool, mcp_path: &str) -> AgentStatus {
    let (mut limited, mut own, mut without) = (Vec::new(), Vec::new(), Vec::new());
    let mut stale = false;
    for a in all.iter().filter(|a| T3_PROVIDERS.contains(&a.id.as_str())) {
        let name = anycu_protocol::agent_display_name(&a.id);
        match &a.entry {
            Some(e) if e.limited => {
                stale |= e.command != mcp_path;
                limited.push(name);
            }
            Some(_) => own.push(name),
            None if a.installed => without.push(name),
            None => {}
        }
    }
    let served = !limited.is_empty() || !own.is_empty();
    let detail = [
        (&limited, "only inside T3 Code"),
        (&own, "everywhere, through its own connection"),
        (&without, "not connected"),
    ]
    .iter()
    .filter(|(names, _)| !names.is_empty())
    .map(|(names, what)| format!("{}: {what}", names.join(", ")))
    .collect::<Vec<_>>()
    .join(". ");
    AgentStatus {
        id: T3_ID.into(),
        name: "T3 Code".into(),
        installed,
        connected: !limited.is_empty(),
        current: served && without.is_empty() && !stale && !mcp_path.is_empty(),
        bypass_servers: Vec::new(),
        detail: served.then_some(detail),
        color: None,
        entry: None,
    }
}

/// Single-quotes `s` for zsh/bash.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The hook command AnyCU adds: `'<bridge>' turn-ended`.
fn turn_end_command(mcp_path: &str) -> String {
    format!("{} turn-ended", shell_quote(mcp_path))
}

/// Claude Code settings with a `Stop` hook that tells AnyCU the turn ended.
fn claude_stop_hooks(mcp_path: &str) -> Value {
    json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": turn_end_command(mcp_path), "timeout": 5}]}]}})
}

/// Codex's top-level `notify` (before the first table).
#[derive(Debug, PartialEq)]
enum Notify {
    Absent,
    /// A one-line array of basic strings: its line's byte range and value.
    Set(std::ops::Range<usize>, Vec<String>),
    /// Set in a form AnyCU doesn't edit (a multi-line array, a trailing comment,
    /// literal strings…).
    Unreadable,
}

/// The key of a TOML `key = value` line, without quotes, and the text after `=`.
/// None for anything else (a dotted key, a table header, a comment, a continuation line).
fn toml_key(line: &str) -> Option<(&str, &str)> {
    let t = line.trim_start();
    let (key, rest) = match t.chars().next()? {
        q @ ('"' | '\'') => {
            let end = t[1..].find(q)? + 1;
            (&t[1..end], &t[end + 1..])
        }
        _ => {
            let end = t
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .unwrap_or(t.len());
            (&t[..end], &t[end..])
        }
    };
    Some((key, rest.trim_start().strip_prefix('=')?))
}

/// The top-level lines (before the first line that starts with `[`) whose key is
/// `notify`, quoted or not. Only a candidate: `codex_notify` also checks the whole file.
fn top_level_notify(toml: &str) -> impl Iterator<Item = (std::ops::Range<usize>, &str)> {
    let mut pos = 0;
    toml.split_inclusive('\n')
        .take_while(|line| !line.trim_start().starts_with('['))
        .filter_map(move |line| {
            let start = pos;
            pos += line.len();
            toml_key(line)
                .filter(|(k, _)| *k == "notify")
                .map(|(_, v)| (start..pos, v))
        })
}

/// Whether a line anywhere in the file might set or define `notify` (or a table under
/// it): a `key = value` line or a table header with a key segment `notify` (quotes and
/// spaces trimmed), or a quoted key with an escape (`"notify"`), which AnyCU
/// doesn't decode. Deliberately broad: lines inside multi-line strings or arrays, and
/// `notify` inside tables, count too, so anything unusual reads as unreadable.
fn notify_like(line: &str) -> bool {
    let t = line.trim();
    let key = if let Some(h) = t.strip_prefix('[') {
        h.trim_start_matches('[')
            .split(']')
            .next()
            .unwrap_or_default()
    } else if let Some((k, _)) = t.split_once('=') {
        k
    } else {
        return false;
    };
    key.contains('\\')
        || key
            .split('.')
            .any(|seg| seg.trim().trim_matches(|c| c == '"' || c == '\'').trim() == "notify")
}

/// Codex's top-level `notify`. `Set` only when exactly one line in the whole file looks
/// like a `notify` key (`notify_like`), it's a plain top-level line found before any
/// table, no multi-line string starts before it, and its value is a one-line array of
/// basic strings. Any other `notify`-like line: `Unreadable`, and nothing is changed
/// (a second `notify` would stop Codex from loading its config).
fn codex_notify(toml: &str) -> Notify {
    let like = toml.lines().filter(|l| notify_like(l)).count();
    if like == 0 {
        return Notify::Absent;
    }
    let mut found = top_level_notify(toml);
    let (Some((range, v)), None, 1) = (found.next(), found.next(), like) else {
        return Notify::Unreadable;
    };
    let before = &toml[..range.start];
    if before.contains("\"\"\"") || before.contains("'''") {
        return Notify::Unreadable;
    }
    // Basic strings in a one-line array read as JSON.
    match serde_json::from_str(v.trim()) {
        Ok(v) => Notify::Set(range, v),
        Err(_) => Notify::Unreadable,
    }
}

/// `notify` that tells AnyCU each turn ended, then runs the program already set (if
/// any) with the same arguments: `["<bridge>", "turn-ended", "--then", <old…>]`. None if the
/// current value can't be read (then nothing is changed). Already wrapped: as is.
fn codex_notify_wrapped(toml: &str, mcp_path: &str) -> Option<String> {
    let old = match codex_notify(toml) {
        Notify::Set(_, v) => v,
        Notify::Absent => Vec::new(),
        Notify::Unreadable => return None,
    };
    let old = unwrap_notify(&old).unwrap_or(old);
    let mut v = vec![mcp_path.to_string(), "turn-ended".to_string()];
    if !old.is_empty() {
        v.push("--then".into());
        v.extend(old);
    }
    serde_json::to_string(&v).ok()
}

/// The `notify` AnyCU wrapped: the user's own program (empty if there was none).
fn unwrap_notify(v: &[String]) -> Option<Vec<String>> {
    let is_ours = v.first().is_some_and(|c| c.ends_with("/anycu-mcp"))
        && v.get(1).map(String::as_str) == Some("turn-ended");
    if !is_ours {
        return None;
    }
    Some(match v.get(2).map(String::as_str) {
        Some("--then") => v[3..].to_vec(),
        _ => Vec::new(),
    })
}

/// The lines before the first table (the first line that starts with `[`).
fn top_level_lines(toml: &str) -> impl Iterator<Item = &str> {
    toml.split_inclusive('\n')
        .take_while(|line| !line.trim_start().starts_with('['))
}

/// Whether `before` ends inside a multi-line string (`"""` or `'''` opened and not closed).
fn in_multiline_string(before: &str) -> bool {
    let mut rest = before;
    loop {
        let open = match (rest.find("\"\"\""), rest.find("'''")) {
            (None, None) => return false,
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) | (None, Some(a)) => a,
        };
        let q = &rest[open..open + 3];
        rest = &rest[open + 3..];
        match rest.find(q) {
            Some(close) => rest = &rest[close + 3..],
            None => return true,
        }
    }
}

/// AnyCU's own notify wrapper, found for taking it out: the only top-level line that
/// looks like a `notify` key (`notify_like`), outside any multi-line string, whose value is
/// a one-line array of basic strings that `unwrap_notify` recognises. Looser than
/// `codex_notify` on purpose: `notify`-like lines in tables (`[mcp_servers.notify]`,
/// `[profiles.x]` `notify = …`) or after a multi-line string don't stop AnyCU from
/// taking out its own wrapper, since that only puts back the user's own program (or
/// nothing) on the same line. Adding or changing the wrapper still needs `codex_notify`.
fn codex_own_notify(toml: &str) -> Option<(std::ops::Range<usize>, Vec<String>)> {
    if top_level_lines(toml).filter(|l| notify_like(l)).count() != 1 {
        return None;
    }
    let mut found = top_level_notify(toml);
    let (Some((range, v)), None) = (found.next(), found.next()) else {
        return None;
    };
    if in_multiline_string(&toml[..range.start]) {
        return None;
    }
    let v: Vec<String> = serde_json::from_str(v.trim()).ok()?;
    unwrap_notify(&v)?;
    Some((range, v))
}

/// Codex's config text with AnyCU's notify wrapper added (`on`) or taken out. None
/// when nothing should be written: a notify AnyCU can't read (`on`), no wrapper of
/// its own to take out (off, `codex_own_notify`), or a result that wouldn't have exactly
/// one top-level notify (`on`; when taking it out, the user's own or none, and no wrapper
/// left), which Codex would refuse to load.
pub(crate) fn codex_notify_edit(text: &str, on: bool, mcp_path: &str) -> Option<String> {
    if !on {
        let (range, v) = codex_own_notify(text)?;
        // The user's own program (a wrapper nested by an older copy is taken out too).
        let mut old = unwrap_notify(&v)?;
        while let Some(inner) = unwrap_notify(&old) {
            old = inner;
        }
        let new_text = if old.is_empty() {
            format!("{}{}", &text[..range.start], &text[range.end..])
        } else {
            let o = serde_json::to_string(&old).ok()?;
            format!(
                "{}notify = {o}\n{}",
                &text[..range.start],
                &text[range.end..]
            )
        };
        // Exactly the user's notify (or none) left at the top level, and none of ours.
        let like = top_level_lines(&new_text)
            .filter(|l| notify_like(l))
            .count();
        let ours_left = top_level_notify(&new_text).any(|(_, v)| {
            serde_json::from_str::<Vec<String>>(v.trim())
                .map_or(true, |v| unwrap_notify(&v).is_some())
        });
        return (like == usize::from(!old.is_empty()) && !ours_left).then_some(new_text);
    }
    let current = codex_notify(text);
    let n = codex_notify_wrapped(text, mcp_path)?;
    let new_text = match &current {
        Notify::Set(range, _) => format!(
            "{}notify = {n}\n{}",
            &text[..range.start],
            &text[range.end..]
        ),
        _ => format!("notify = {n}\n{text}"),
    };
    // Check the result the same way it will be read: exactly one notify, and ours.
    let ok = match codex_notify(&new_text) {
        Notify::Set(_, v) => unwrap_notify(&v).is_some(),
        Notify::Absent | Notify::Unreadable => false,
    };
    ok.then_some(new_text)
}

/// Adds (or removes) the AnyCU notify wrapper in Codex's config, as text. Returns
/// whether the wrapper is now set (`on`) or was taken out (off).
///
/// The wrapper makes the user's own `notify` run through AnyCU's bridge, so if
/// AnyCU is moved or deleted while Codex still has it, Codex can't start the program
/// and the user's notify stops too. Disconnecting takes it out; so does every
/// launch when Codex no longer has an `anycu` entry (`clear_orphan_hooks`),
/// and reconnecting a moved copy points it at the new bridge.
fn codex_set_notify(on: bool, mcp_path: &str) -> Result<bool, String> {
    let path = home().join(".codex/config.toml");
    let text = codex_config();
    let Some(new_text) = codex_notify_edit(&text, on, mcp_path) else {
        return Ok(false);
    };
    if new_text != text {
        backup_once(&path);
        std::fs::write(&path, new_text).map_err(|e| e.to_string())?;
    }
    Ok(true)
}

/// A `Stop` hook group made only of AnyCU's turn-end command (any copy of the bridge).
fn is_turn_end_group(g: &Value) -> bool {
    g.get("hooks").and_then(Value::as_array).is_some_and(|hs| {
        !hs.is_empty()
            && hs.iter().all(|h| {
                h.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|c| c.contains("anycu-mcp") && c.ends_with("turn-ended"))
            })
    })
}

/// Adds (or removes) AnyCU's `Stop` hook in Claude Code's user settings. Returns
/// whether the hook is now set (`on`) or was taken out (off). Same caveat as Codex's
/// `notify`: a hook left behind runs a bridge that may be gone (`clear_orphan_hooks`).
fn claude_set_stop_hook(on: bool, mcp_path: &str) -> Result<bool, String> {
    let path = home().join(".claude/settings.json");
    if !on {
        let ours = read_json(&path).is_some_and(|v| {
            v.pointer("/hooks/Stop")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(is_turn_end_group))
        });
        if !ours {
            return Ok(false);
        }
    }
    edit_json(&path, |root| {
        let hooks = servers_mut(root, "hooks")?;
        let arr = filled(hooks, "Stop", json!([]))
            .as_array_mut()
            .ok_or("has a `Stop` hook of another kind.")?;
        // Drop AnyCU's own groups (any copy of the bridge), keep everything else.
        arr.retain(|g| !is_turn_end_group(g));
        if on {
            arr.push(claude_stop_hooks(mcp_path)["hooks"]["Stop"][0].clone());
        }
        if arr.is_empty() {
            hooks.remove("Stop");
        }
        if hooks.is_empty() {
            root.remove("hooks");
        }
        Ok(())
    })?;
    Ok(true)
}

/// Whether a connected agent's `--turn-end-hook` flag matches its hook: the bridge must
/// say it has a turn-end signal exactly when one is set up for this copy of the bridge
/// (a flag without the hook keeps tasks open; a hook without the flag is a leftover).
/// Claude Code: the entry's args in `~/.claude.json` and the `Stop` hook in its settings.
fn claude_turn_end_consistent(
    claude_json: Option<&Value>,
    settings: Option<&Value>,
    mcp_path: &str,
) -> bool {
    let flag = claude_json
        .and_then(|v| v.pointer("/mcpServers/anycu/args"))
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("--turn-end-hook")));
    let cmd = turn_end_command(mcp_path);
    let hook = settings
        .and_then(|v| v.pointer("/hooks/Stop"))
        .and_then(Value::as_array)
        .is_some_and(|gs| {
            gs.iter().any(|g| {
                is_turn_end_group(g)
                    && g["hooks"]
                        .as_array()
                        .is_some_and(|hs| hs.iter().any(|h| h["command"] == cmd.as_str()))
            })
        });
    flag == hook
}

/// Codex: the `--turn-end-hook` in `[mcp_servers.anycu]` and the notify wrapper
/// pointing at this bridge, in a notify AnyCU reads (`codex_notify`). A wrapper of
/// AnyCU's that doesn't count as the hook (another copy's bridge, or a file
/// `codex_notify` won't edit) is a leftover even without the flag: connecting again takes
/// it out (`connect` removes it when it can't set the hook).
fn codex_turn_end_consistent(toml: &str, mcp_path: &str) -> bool {
    let flag = codex_entry(toml).is_some_and(|b| b.contains("--turn-end-hook"));
    let hook = match codex_notify(toml) {
        Notify::Set(_, v) => {
            unwrap_notify(&v).is_some() && v.first().map(String::as_str) == Some(mcp_path)
        }
        _ => false,
    };
    if hook {
        flag
    } else {
        !flag && codex_own_notify(toml).is_none()
    }
}

const CODEX_HEADER: &str = "[mcp_servers.anycu]";

/// Where the body of that table begins, right after its header: a line of its own, not one in a
/// comment or a string.
fn codex_entry_at(toml: &str) -> Option<usize> {
    let headers = toml.match_indices(CODEX_HEADER);
    let mut lines = headers.filter(|(at, _)| {
        let line = toml[..*at].rfind('\n').map_or(0, |n| n + 1);
        toml[line..*at].trim().is_empty() && !in_multiline_string(&toml[..line])
    });
    lines.next().map(|(at, _)| at + CODEX_HEADER.len())
}

/// The body of Codex's `[mcp_servers.anycu]` table (up to the next table).
fn codex_entry(toml: &str) -> Option<&str> {
    let body = &toml[codex_entry_at(toml)?..];
    Some(&body[..body.find("\n[").unwrap_or(body.len())])
}

/// The `command = "…"` of Codex's `[mcp_servers.anycu]` table.
fn codex_command(toml: &str) -> Option<String> {
    let line = codex_entry(toml)?
        .lines()
        .find(|l| l.trim_start().starts_with("command"))?;
    let v = line.split_once('=')?.1.trim();
    Some(v.trim_matches('"').to_string())
}

fn backup_once(path: &Path) {
    let b = path.with_extension(format!(
        "{}.anycu-backup",
        path.extension().and_then(|e| e.to_str()).unwrap_or("bak")
    ));
    if path.exists() && !b.exists() {
        let _ = std::fs::copy(path, b);
    }
}

fn edit_json(
    path: &Path,
    f: impl FnOnce(&mut Map<String, Value>) -> Result<(), String>,
) -> Result<(), String> {
    let old = if path.exists() {
        std::fs::read_to_string(path).map_err(|e| e.to_string())?
    } else {
        String::new()
    };
    let text = json_edited(&old, f).map_err(|e| format!("{} {e}", path.display()))?;
    backup_once(path);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| e.to_string())
}

/// The text of a JSON file with `f` done to it. `Err`: what the file is, to say after its name.
pub(crate) fn json_edited(
    text: &str,
    f: impl FnOnce(&mut Map<String, Value>) -> Result<(), String>,
) -> Result<String, String> {
    // Strict JSON only: rewriting a file with comments would drop them.
    let mut root: Value = if text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(text)
            .map_err(|_| "has comments or isn't plain JSON; add AnyCU to it by hand.")?
    };
    f(root.as_object_mut().ok_or("is not a JSON object")?)?;
    Ok(serde_json::to_string_pretty(&root).map_err(|e| e.to_string())? + "\n")
}

pub(crate) fn servers_mut<'a>(
    root: &'a mut Map<String, Value>,
    key: &str,
) -> Result<&'a mut Map<String, Value>, String> {
    let of_another_kind = || format!("has a `{key}` of another kind; add AnyCU to it by hand.");
    let v = filled(root, key, json!({}));
    v.as_object_mut().ok_or_else(of_another_kind)
}

/// The value of `key`; `empty` when there is none.
fn filled<'a>(root: &'a mut Map<String, Value>, key: &str, empty: Value) -> &'a mut Value {
    let v = root.entry(key).or_insert(Value::Null);
    if v.is_null() {
        *v = empty;
    }
    v
}

/// Lets AnyCU's tools run in Claude Code without a per-tool prompt there:
/// AnyCU itself asks the user (app access, risky actions).
fn claude_code_allow(allow: bool) -> Result<(), String> {
    let path = home().join(".claude/settings.json");
    edit_json(&path, |root| {
        let perms = servers_mut(root, "permissions")?;
        let arr = filled(perms, "allow", json!([]))
            .as_array_mut()
            .ok_or("has an `allow` of another kind.")?;
        arr.retain(|v| v.as_str() != Some("mcp__anycu"));
        if allow {
            arr.push(json!("mcp__anycu"));
        }
        Ok(())
    })
}

/// Same for Codex: `approval_mode = "approve"` for each AnyCU tool.
fn codex_approve_tools() -> Result<(), String> {
    if let Some(text) = codex_with_tools(&codex_config()) {
        let path = home().join(".codex/config.toml");
        backup_once(&path);
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A `tools…` key in the entry itself, or one with an escape, which AnyCU doesn't decode.
fn tools_key(line: &str) -> bool {
    let key = line.split_once('=').map_or("", |(k, _)| k);
    let first = key.split('.').next().unwrap_or_default();
    key.contains('\\') || first.trim().trim_matches(['"', '\'']) == "tools"
}

/// A header for the entry's tools, or one with an escape, that isn't `[mcp_servers.anycu.tools.<tool>]`.
fn tools_header_of_another_form(line: &str) -> bool {
    let head = line.trim_start().split(']').next().unwrap_or_default();
    let plain = head.replace(['"', '\'', ' ', '\t'], "");
    head.starts_with('[')
        && (head.contains('\\')
            || plain == "[mcp_servers.anycu.tools"
            || (plain.starts_with("[mcp_servers.anycu.tools.") && plain != head))
}

/// Codex's config text with the approval for the tools that have none. None: nothing to add, or
/// the entry or its tools are written another way than AnyCU's (a tool there twice would stop Codex
/// from loading its config).
pub(crate) fn codex_with_tools(toml: &str) -> Option<String> {
    let entry = codex_entry(toml)?;
    if entry.lines().any(tools_key) || toml.lines().any(tools_header_of_another_form) {
        return None;
    }
    let mut text = toml.to_string();
    for t in TOOL_NAMES {
        let header = format!("[mcp_servers.anycu.tools.{t}]");
        if !text.contains(&header) {
            if !text.ends_with('\n') && !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&format!("\n{header}\napproval_mode = \"approve\"\n"));
        }
    }
    (text != toml).then_some(text)
}

/// Codex's config text with AnyCU's entry allowing at least `secs` for one tool call
/// (`tool_timeout_sec`; Codex gives up after 60 s without it). None when nothing is to be
/// written: no entry, a value as long or longer, or one AnyCU can't read.
pub(crate) fn codex_with_limit(toml: &str, secs: u64) -> Option<String> {
    let entry = codex_entry(toml)?;
    let start = entry.as_ptr() as usize - toml.as_ptr() as usize;
    let mut at = start;
    for line in entry.split_inclusive('\n') {
        if let Some(("tool_timeout_sec", v)) = toml_key(line) {
            let old = v.split('#').next().unwrap_or_default();
            if codex_seconds(old)? >= secs as f64 {
                return None;
            }
            let from = at + line.len() - v.len();
            let to = from + old.trim_end().len();
            return Some(format!("{} {secs}{}", &toml[..from], &toml[to..]));
        }
        at += line.len();
    }
    // Written another way (`tool_timeout_sec.x = 1`, a table): a second one would stop Codex from loading its config.
    let key = |l: &str| {
        l.split('=')
            .next()
            .unwrap_or_default()
            .contains("tool_timeout_sec")
    };
    if entry
        .lines()
        .any(|l| !l.trim_start().starts_with('#') && key(l))
    {
        return None;
    }
    // After the header's line (which may end in a comment).
    let (head, rest) = toml.split_at(start + entry.find('\n').unwrap_or(entry.len()));
    Some(format!("{head}\ntool_timeout_sec = {secs}{rest}"))
}

fn codex_seconds(v: &str) -> Option<f64> {
    v.trim().replace('_', "").parse().ok()
}

/// The limit AnyCU's entry in Codex has now, in whole seconds (0: none).
fn codex_limit_now() -> u64 {
    let toml = codex_config();
    codex_entry(&toml)
        .and_then(|e| {
            e.lines()
                .filter_map(toml_key)
                .find(|(k, _)| *k == "tool_timeout_sec")
        })
        .and_then(|(_, v)| codex_seconds(v.split('#').next()?))
        .map_or(0, |s| s.ceil() as u64)
}

fn codex_set_limit(secs: u64) -> Result<(), String> {
    let path = home().join(".codex/config.toml");
    if let Some(text) = codex_with_limit(&codex_config(), secs) {
        backup_once(&path);
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// T3 Code: adds an entry with `--only-in t3-code` to every installed agent T3 Code runs
/// (`T3_PROVIDERS`) that has no entry, and points limited ones of another copy at this one.
/// An agent the user connected itself already serves T3 Code and is left alone. No
/// turn-end hooks: they would run in that agent's sessions outside T3 Code too, so tasks
/// end after the idle wait.
fn t3_connect(mcp_path: &str, codex_limit: u64) -> Result<String, String> {
    let installed: Vec<AgentStatus> = status(mcp_path)
        .into_iter()
        .filter(|a| a.installed && T3_PROVIDERS.contains(&a.id.as_str()))
        .collect();
    if installed.is_empty() {
        return Err(
            "None of the agents T3 Code runs (Claude, Codex, OpenCode) is installed.".into(),
        );
    }
    let todo: Vec<AgentStatus> = installed
        .into_iter()
        .filter(|a| t3_needs_entry(a, mcp_path))
        .collect();
    if todo.is_empty() {
        return Ok("T3 Code already has AnyCU in every agent it runs here.".into());
    }
    let mut done = Vec::new();
    let mut failed = Vec::new();
    for a in todo {
        match t3_connect_one(&a.id, mcp_path, codex_limit) {
            Ok(()) => done.push(a.name),
            Err(e) => failed.push(format!("{}: {e}", a.name)),
        }
    }
    if done.is_empty() {
        return Err(failed.join("; "));
    }
    let mut msg = format!(
        "T3 Code now uses AnyCU with {}. Start a new thread to pick it up; outside T3 Code these agents keep their own tools.",
        done.join(", ")
    );
    if !failed.is_empty() {
        msg.push_str(&format!(" Not connected: {}.", failed.join("; ")));
    }
    Ok(msg)
}

/// Whether connecting T3 Code writes a limited entry into this agent.
fn t3_needs_entry(a: &AgentStatus, mcp_path: &str) -> bool {
    a.entry
        .as_ref()
        .is_none_or(|e| e.limited && e.command != mcp_path)
}

fn t3_connect_one(id: &str, mcp_path: &str, codex_limit: u64) -> Result<(), String> {
    match id {
        "claude-code" => {
            let _ = run(&["claude", "mcp", "remove", "anycu", "-s", "user"]);
            let _ = claude_set_stop_hook(false, "");
            let mut add = vec![
                "claude", "mcp", "add", "-s", "user", "anycu", "--", mcp_path,
            ];
            add.extend_from_slice(T3_ARGS);
            run(&add)?;
            claude_code_allow(true)
        }
        "codex" => {
            let limit = codex_limit.max(codex_limit_now());
            let _ = run(&["codex", "mcp", "remove", "anycu"]);
            let _ = codex_set_notify(false, "");
            let mut add = vec!["codex", "mcp", "add", "anycu", "--", mcp_path];
            add.extend_from_slice(T3_ARGS);
            run(&add)?;
            codex_forward_t3_env()?;
            codex_set_limit(limit)?;
            codex_approve_tools()
        }
        id => {
            let a = json_agents()
                .into_iter()
                .find(|a| a.id == id)
                .ok_or_else(|| format!("Unknown agent {id}"))?;
            let entry = a.shape.entry_with(mcp_path, T3_ARGS);
            let r = edit_json(&a.path, |root| {
                servers_mut(root, a.shape.key())?.insert("anycu".into(), entry.clone());
                Ok(())
            });
            if r.is_err() {
                insert_into_jsonc(&a.path, a.shape.key(), &entry).map_err(|_| r.unwrap_err())?;
            }
            Ok(())
        }
    }
}

/// Codex starts MCP servers with only a few environment variables. The bridge needs
/// `T3CODE_THREAD_ID` to know it runs in T3 Code, so the entry forwards it (`env_vars`).
fn codex_forward_t3_env() -> Result<(), String> {
    match codex_with_t3_env(&codex_config())? {
        Some(text) => {
            let path = home().join(".codex/config.toml");
            std::fs::write(&path, text).map_err(|e| e.to_string())
        }
        None => Ok(()),
    }
}

/// Codex's config text with that variable forwarded. None: the entry already names some.
pub(crate) fn codex_with_t3_env(text: &str) -> Result<Option<String>, String> {
    let Some(at) = codex_entry_at(text) else {
        return Err("Codex's anycu entry was not written.".into());
    };
    if codex_entry(text).is_some_and(|e| e.contains("env_vars")) {
        return Ok(None);
    }
    let mut out = String::with_capacity(text.len() + 64);
    out.push_str(&text[..at]);
    out.push_str("\nenv_vars = [\"T3CODE_THREAD_ID\"]");
    out.push_str(&text[at..]);
    Ok(Some(out))
}

/// Removes the T3 Code entries (those with `--only-in`), leaving agents' own entries alone.
fn t3_disconnect() -> Result<String, String> {
    let mut removed = Vec::new();
    for a in status("") {
        if a.entry.as_ref().is_some_and(|e| e.limited) {
            remove_entry(&a.id)?;
            removed.push(a.name);
        }
    }
    Ok(if removed.is_empty() {
        "T3 Code wasn't connected.".into()
    } else {
        format!("Removed from T3 Code ({}).", removed.join(", "))
    })
}

/// The names an agent's sessions report (`clientInfo`, through `agent_display_name`), for the
/// rule that connecting it makes. T3 Code's sessions report the agent it runs.
pub(crate) fn session_names(agent: &str, mcp_path: &str) -> Vec<String> {
    if agent != T3_ID {
        // Each agent's id begins as the name its sessions report does.
        return vec![anycu_protocol::agent_display_name(agent)];
    }
    status(mcp_path)
        .iter()
        .filter(|a| T3_PROVIDERS.contains(&a.id.as_str()) && a.entry.is_some())
        .map(|a| anycu_protocol::agent_display_name(&a.id))
        .collect()
}

/// Adds AnyCU to an agent, replacing an entry limited to T3 Code (the full one serves T3
/// Code too). `mcp_path` is the bridge inside the app bundle; `codex_limit` the seconds Codex
/// must allow for one call (a longer limit already there stays).
pub fn connect(agent: &str, mcp_path: &str, codex_limit: u64) -> Result<String, String> {
    if mcp_path.is_empty() || !Path::new(mcp_path).exists() {
        return Err("AnyCU's MCP bridge was not found.".into());
    }
    match agent {
        T3_ID => t3_connect(mcp_path, codex_limit),
        "claude-code" => {
            let _ = run(&["claude", "mcp", "remove", "anycu", "-s", "user"]);
            // The hook goes in first: the bridge says it has one only when it's really there.
            let hook = claude_set_stop_hook(true, mcp_path).unwrap_or(false);
            if !hook {
                // No hook without the flag: take out any copy's leftover.
                let _ = claude_set_stop_hook(false, "");
            }
            let mut add = vec!["claude", "mcp", "add", "-s", "user", "anycu", "--"];
            add.push(mcp_path);
            if hook {
                add.push("--turn-end-hook");
            }
            if let Err(e) = run(&add) {
                let _ = claude_set_stop_hook(false, "");
                return Err(e);
            }
            claude_code_allow(true)?;
            Ok(
                "Claude Code now uses AnyCU. Restart open Claude Code sessions to pick it up."
                    .into(),
            )
        }
        "codex" => {
            let limit = codex_limit.max(codex_limit_now());
            let _ = run(&["codex", "mcp", "remove", "anycu"]);
            // As for Claude Code: `--turn-end-hook` only with the notify wrapper in place
            // (a notify AnyCU can't read is left alone).
            let hook = codex_set_notify(true, mcp_path).unwrap_or(false);
            if !hook {
                // No wrapper without the flag: take out any copy's leftover that AnyCU
                // can still find (`codex_own_notify`).
                let _ = codex_set_notify(false, "");
            }
            let mut add = vec!["codex", "mcp", "add", "anycu", "--", mcp_path];
            if hook {
                add.push("--turn-end-hook");
            }
            if let Err(e) = run(&add) {
                let _ = codex_set_notify(false, "");
                return Err(e);
            }
            codex_set_limit(limit)?;
            codex_approve_tools()?;
            Ok(
                "Codex and the ChatGPT app now use AnyCU. Restart open sessions to pick it up."
                    .into(),
            )
        }
        id => {
            let a = json_agents()
                .into_iter()
                .find(|a| a.id == id)
                .ok_or_else(|| format!("Unknown agent {id}"))?;
            if let Some((path, shape)) = &a.old {
                let entry = json_entry(&servers_in(path, *shape), *shape);
                if entry.is_some_and(|e| e.command.ends_with("/anycu-mcp")) {
                    edit_json(path, |root| {
                        servers_mut(root, shape.key())?
                            .insert("anycu".into(), shape.entry(mcp_path));
                        Ok(())
                    })?;
                }
            }
            let r = edit_json(&a.path, |root| {
                if matches!(a.shape, Shape::Muse) {
                    // Without it Muse Code refuses the whole file.
                    root.entry("schema_version").or_insert(json!(1));
                }
                servers_mut(root, a.shape.key())?.insert("anycu".into(), a.shape.entry(mcp_path));
                Ok(())
            });
            if r.is_err() {
                // A settings file with comments: insert the entry as text, keeping the comments.
                insert_into_jsonc(&a.path, a.shape.key(), &a.shape.entry(mcp_path))
                    .map_err(|_| r.unwrap_err())?;
            }
            Ok(format!(
                "{} now uses AnyCU. Restart {} to pick it up.",
                a.name, a.name
            ))
        }
    }
}

/// Adds `"key": {"anycu": entry}` right after the opening brace of a
/// JSON-with-comments file, when the file has no `key` section yet.
fn insert_into_jsonc(path: &Path, key: &str, entry: &Value) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let out = jsonc_with(&text, key, entry)?;
    backup_once(path);
    std::fs::write(path, out).map_err(|e| e.to_string())
}

pub(crate) fn jsonc_with(text: &str, key: &str, entry: &Value) -> Result<String, String> {
    let parsed: Value = serde_json::from_str(&strip_jsonc(text)).map_err(|e| e.to_string())?;
    let empty = parsed.as_object().ok_or("not an object")?.is_empty();
    if parsed.get(key).is_some() {
        return Err(format!("{key} already exists"));
    }
    let brace = first_code_brace(text).ok_or("no opening brace")?;
    let block =
        serde_json::to_string_pretty(&json!({ "anycu": entry })).map_err(|e| e.to_string())?;
    let block = block.replace('\n', "\n  ");
    let insert = format!("\n  \"{key}\": {block}{}", if empty { "" } else { "," });
    let mut out = text.to_string();
    out.insert_str(brace + 1, &insert);
    // Never write something that no longer parses.
    serde_json::from_str::<Value>(&strip_jsonc(&out)).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Byte offset of the first `{` that isn't inside a comment.
fn first_code_brace(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && !matches!(b[i], b'\n' | b'\r') {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
            }
            b'{' => return Some(i),
            _ => i += 1,
        }
    }
    None
}

/// Removes AnyCU from an agent, for T3 Code's sessions of it too: the message says so.
pub fn disconnect(agent: &str) -> Result<String, String> {
    if agent == T3_ID {
        return t3_disconnect();
    }
    let mut msg = remove_entry(agent)?;
    if T3_PROVIDERS.contains(&agent) && t3_installed() {
        msg.push_str(" T3 Code can't use AnyCU with it either; connect T3 Code to allow it there.");
    }
    Ok(msg)
}

fn remove_entry(agent: &str) -> Result<String, String> {
    match agent {
        "claude-code" => {
            run(&["claude", "mcp", "remove", "anycu", "-s", "user"])?;
            let _ = claude_code_allow(false);
            let _ = claude_set_stop_hook(false, "");
            Ok("Removed from Claude Code.".into())
        }
        "codex" => {
            let r = run(&["codex", "mcp", "remove", "anycu"]).map(|_| "Removed from Codex.".into());
            let _ = codex_set_notify(false, "");
            r
        }
        id => {
            let a = json_agents()
                .into_iter()
                .find(|a| a.id == id)
                .ok_or_else(|| format!("Unknown agent {id}"))?;
            for (path, shape) in std::iter::once((a.path, a.shape)).chain(a.old) {
                let none =
                    read_json(&path).is_some() && !servers_in(&path, shape).contains_key("anycu");
                if path.exists() && !none {
                    edit_json(&path, |root| {
                        servers_mut(root, shape.key())?.remove("anycu");
                        Ok(())
                    })?;
                }
            }
            Ok(format!("Removed from {}.", a.name))
        }
    }
}

/// The agents with an `anycu` entry, one limited to T3 Code included.
pub(crate) fn connected_names() -> Vec<String> {
    let all = status("").into_iter().filter(|a| a.entry.is_some());
    all.map(|a| a.name).collect()
}

/// Takes AnyCU out of every agent, as Disconnect does, and out of turn-end hooks left without
/// an entry. Returns (agent name, why) for each it is still in.
pub(crate) fn disconnect_all() -> Vec<(String, String)> {
    let mut why = std::collections::HashMap::new();
    for a in status("").iter().filter(|a| a.entry.is_some()) {
        if let Err(e) = remove_entry(&a.id) {
            why.insert(a.name.clone(), e);
        }
    }
    let left = status("");
    let mut out: Vec<_> = clear_orphan_hooks(left.iter().filter(|a| a.entry.is_none()))
        .into_iter()
        .filter_map(|(name, r)| Some((name, r.err()?)))
        .collect();
    // What counts is what their settings say now.
    out.extend(left.iter().filter(|a| a.entry.is_some()).map(|a| {
        let e = why.remove(&a.name);
        (
            a.name.clone(),
            e.unwrap_or_else(|| "Its settings still name AnyCU.".into()),
        )
    }));
    out
}

/// A home folder of its own for a test on this thread.
#[cfg(test)]
pub(crate) fn scratch(name: &str) -> PathBuf {
    let h = std::env::temp_dir().join(format!("us-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&h);
    std::fs::create_dir_all(&h).unwrap();
    TEST_HOME.set(Some(h.clone()));
    h
}

/// Repairs what the user connected, when the installed app starts: entries that point at
/// another copy of the bridge, turn-end flags that don't match their hook, Codex's approval
/// for tools added since, its limit for one call, and turn-end hooks left without an entry. Never connects or
/// disconnects an agent.
/// Returns (agent name, result) for each agent it changed.
pub fn repair(mcp_path: &str, codex_limit: u64) -> Vec<(String, Result<String, String>)> {
    let all = status(mcp_path);
    let mut out = clear_orphan_hooks(all.iter().filter(|a| !a.connected));
    if !Path::new(mcp_path).exists() {
        return out;
    }
    for a in all.iter().filter(|a| a.installed) {
        if needs_repair(a, mcp_path) {
            let r = if a.connected {
                connect(&a.id, mcp_path, codex_limit)
            } else {
                t3_connect_one(&a.id, mcp_path, codex_limit).map(|()| "Updated for T3 Code.".into())
            };
            out.push((a.name.clone(), r));
        } else if a.id == "codex" && a.entry.as_ref().is_some_and(|e| e.command == mcp_path) {
            let _ = codex_set_limit(codex_limit);
            if a.current {
                let _ = codex_approve_tools();
            }
        }
    }
    out
}

/// Whether an agent's entry (its own or a limited one) runs another copy of the bridge, or
/// its turn-end flag doesn't match its hook. An entry that runs something else is the
/// user's own and is left alone.
fn needs_repair(a: &AgentStatus, mcp_path: &str) -> bool {
    a.entry.as_ref().is_some_and(|e| {
        e.command.ends_with("/anycu-mcp")
            && (e.command != mcp_path || (!e.limited && !turn_end_consistent(&a.id, mcp_path)))
    })
}

/// Whether a connected agent's `--turn-end-hook` flag matches its hook
/// (`claude_turn_end_consistent`, `codex_turn_end_consistent`). Other agents have neither.
fn turn_end_consistent(id: &str, mcp_path: &str) -> bool {
    match id {
        "claude-code" => claude_turn_end_consistent(
            read_json(&home().join(".claude.json")).as_ref(),
            read_json(&home().join(".claude/settings.json")).as_ref(),
            mcp_path,
        ),
        "codex" => codex_turn_end_consistent(&codex_config(), mcp_path),
        _ => true,
    }
}

/// Takes AnyCU's turn-end hook (Claude Code's `Stop` hook, Codex's `notify` wrapper)
/// out of agents that have no `anycu` entry any more, e.g. because the user removed
/// the entry by hand: otherwise it keeps running the bridge, and a wrapped `notify` stops
/// running the user's own program once AnyCU is moved or deleted.
fn clear_orphan_hooks<'a>(
    unconnected: impl Iterator<Item = &'a AgentStatus>,
) -> Vec<(String, Result<String, String>)> {
    unconnected
        .filter_map(|a| {
            let r = match a.id.as_str() {
                "claude-code" => claude_set_stop_hook(false, ""),
                "codex" => codex_set_notify(false, ""),
                _ => return None,
            };
            match r {
                Ok(false) => None,
                Ok(true) => Some(Ok("Removed AnyCU's leftover turn-end hook.".into())),
                Err(e) => Some(Err(e)),
            }
            .map(|r| (a.name.clone(), r))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Connecting names the agent as its sessions do, and only two makers' agents have a known signer.
    #[test]
    fn a_connected_agent_goes_by_its_session_name() {
        // `clientInfo.name` as each agent sends it (from its source or its traffic; Cursor's,
        // Windsurf's and Claude's from public lists; Antigravity's not known).
        for (id, client) in [
            ("claude-code", "claude-code"),
            ("codex", "codex-mcp-client"),
            ("claude-desktop", "claude-ai"),
            ("cursor", "cursor-vscode"),
            ("opencode", "opencode"),
            ("gemini", "gemini-cli-mcp-client"),
            ("zed", "Zed"),
            ("vscode", "Visual Studio Code"),
            ("windsurf", "windsurf-client"),
        ] {
            let session = anycu_protocol::agent_display_name(client);
            let known = ["claude-code", "codex", "claude-desktop"].contains(&id);
            assert_eq!(known_signer(&session).is_some(), known, "{id}");
            assert_eq!(session_names(id, MCP), [session], "{id}");
        }
        // T3 Code: the agents it runs that have an entry.
        let codex = r#"["--only-in", "t3-code"]"#;
        let h = test_home("names", json!(T3_ARGS), codex, MCP);
        assert_eq!(session_names(T3_ID, MCP), ["Claude Code", "Codex"]);
        let _ = std::fs::remove_dir_all(h);
    }

    #[test]
    fn t3_entries_are_told_apart() {
        let oc = Shape::OpenCode.entry_with("/b", T3_ARGS);
        assert_eq!(oc["command"], json!(["/b", "--only-in", "t3-code"]));
        assert_eq!(Shape::OpenCode.command_of(&oc), "/b");
        assert!(json_entry_t3(&oc));
        assert!(json_entry_t3(&Shape::McpServers.entry_with("/b", T3_ARGS)));
        assert!(!json_entry_t3(&Shape::McpServers.entry("/b")));
        let t3 = "[mcp_servers.anycu]\ncommand = \"/b\"\nargs = [\"--only-in\", \"t3-code\"]\n\n[mcp_servers.anycu.tools.click]\napproval_mode = \"approve\"\n";
        let e = codex_status_entry(t3).unwrap();
        assert!(e.limited && e.command == "/b");
        let own = "[mcp_servers.anycu]\ncommand = \"/b\"\nargs = []\n";
        assert!(!codex_status_entry(own).unwrap().limited);
    }

    const MCP: &str = "/Applications/AnyCU.app/Contents/MacOS/anycu-mcp";

    /// A temporary home for this test's thread, with Claude Code's and Codex's configs.
    fn test_home(name: &str, claude_args: Value, codex_args: &str, command: &str) -> PathBuf {
        let h = std::env::temp_dir().join(format!("us-{name}-{}", std::process::id()));
        std::fs::create_dir_all(h.join(".codex")).unwrap();
        let entry = json!({"type": "stdio", "command": command, "args": claude_args});
        std::fs::write(
            h.join(".claude.json"),
            json!({"mcpServers": {"anycu": entry}}).to_string(),
        )
        .unwrap();
        std::fs::write(
            h.join(".codex/config.toml"),
            format!("notify = [\"/mine\"]\n\n[mcp_servers.anycu]\ncommand = \"{command}\"\nargs = {codex_args}\n"),
        )
        .unwrap();
        TEST_HOME.set(Some(h.clone()));
        h
    }

    fn get<'a>(all: &'a [AgentStatus], id: &str) -> &'a AgentStatus {
        all.iter().find(|a| a.id == id).unwrap()
    }

    /// T3 Code connected, so Claude Code and Codex hold limited entries.
    #[test]
    fn limited_entries_stay_and_count_only_for_t3_code() {
        let limited = "[\"--only-in\", \"t3-code\"]";
        let h = test_home("t3-only", json!(T3_ARGS), limited, MCP);
        let read = || {
            [".claude.json", ".codex/config.toml"]
                .map(|f| std::fs::read_to_string(h.join(f)).unwrap())
        };
        let before = read();

        let all = status(MCP);
        assert!(get(&all, T3_ID).connected);
        let detail = get(&all, T3_ID).detail.clone().unwrap();
        assert!(
            detail.starts_with("Claude Code, Codex: only inside T3 Code"),
            "{detail}"
        );
        for id in ["claude-code", "codex"] {
            let a = get(&all, id);
            assert!(!a.connected && !a.current && a.detail.is_none(), "{a:?}");
            assert!(!needs_repair(a, MCP) && !t3_needs_entry(a, MCP), "{a:?}");
        }
        // The launch repair with a bridge that exists: nothing while Codex isn't installed (in
        // this home: whether the Mac has it doesn't count), then only Codex's limit, once.
        let bridge = h.join("anycu-mcp");
        std::fs::write(&bridge, "").unwrap();
        let bridge = bridge.to_str().unwrap();
        assert!(repair(MCP, 600).is_empty());
        assert_eq!(read()[0], before[0]);
        let same = test_home("t3-only", json!(T3_ARGS), limited, bridge);
        assert_eq!(same, h);
        let mut before = read();
        assert!(repair(bridge, 600).is_empty());
        assert_eq!(read(), before);
        std::fs::create_dir_all(h.join("bin")).unwrap();
        std::fs::write(h.join("bin/codex"), "").unwrap();
        before[1] = before[1].replace(
            "[mcp_servers.anycu]\n",
            "[mcp_servers.anycu]\ntool_timeout_sec = 600\n",
        );
        for _ in 0..2 {
            assert!(repair(bridge, 600).is_empty());
            assert_eq!(read(), before);
        }
        assert!(!h.join(".claude").exists());
        let _ = std::fs::remove_dir_all(&h);
    }

    /// `codex mcp add` and `remove` for a test's own home (the real ones are never run).
    pub(super) fn fake_codex(argv: &[&str]) -> Option<Result<String, String>> {
        let p = TEST_HOME
            .with_borrow(Clone::clone)?
            .join(".codex/config.toml");
        let mut text = std::fs::read_to_string(&p).unwrap_or_default();
        match argv {
            ["codex", "mcp", "remove", "anycu"] => {
                let mut ours = false;
                text = text
                    .split_inclusive('\n')
                    .filter(|l| {
                        if l.starts_with('[') {
                            ours = l.starts_with("[mcp_servers.anycu");
                        }
                        !ours
                    })
                    .collect();
            }
            ["codex", "mcp", "add", "anycu", "--", mcp, args @ ..] => {
                text += &format!("\n[mcp_servers.anycu]\ncommand = {mcp:?}\nargs = {args:?}\n");
            }
            _ => return None,
        }
        std::fs::write(&p, text).unwrap();
        Some(Ok(String::new()))
    }

    #[test]
    fn codex_waits_as_long_as_anycu_can() {
        let h = test_home("limit", json!([]), "[]", "/old/anycu-mcp");
        let read = || std::fs::read_to_string(h.join(".codex/config.toml")).unwrap();
        let bridge = h.join("anycu-mcp");
        std::fs::write(&bridge, "").unwrap();
        let bridge = bridge.to_str().unwrap();
        let limits = || read().matches("tool_timeout_sec").count();
        connect("codex", bridge, 780).unwrap();
        assert!(read().contains("[mcp_servers.anycu]\ntool_timeout_sec = 780\ncommand"));
        // A longer one stays, also when the entry is written again; a shorter one is raised.
        connect("codex", bridge, 600).unwrap();
        assert!(codex_limit_now() == 780 && limits() == 1, "{}", read());
        t3_connect_one("codex", bridge, 900).unwrap();
        assert!(codex_limit_now() == 900 && limits() == 1, "{}", read());
        disconnect("codex").unwrap();
        assert!(limits() == 0 && read().contains("/mine"), "{}", read());
        let _ = std::fs::remove_dir_all(&h);
    }

    #[test]
    fn codex_limit_is_edited_as_text() {
        let toml = |line: &str| {
            format!(
                "# mine\n[mcp_servers.anycu] # ours\n{line}command = \"/b\"\n\n[mcp_servers.x]\ntool_timeout_sec = 5\n"
            )
        };
        for (before, after) in [
            ("", Some("tool_timeout_sec = 600\n")),
            (
                "tool_timeout_sec = 45.5 # short\n",
                Some("tool_timeout_sec = 600 # short\n"),
            ),
            ("tool_timeout_sec=1_200\n", None),
            ("tool_timeout_sec = 600\n", None),
            ("tool_timeout_sec = \"?\"\n", None),
            ("tool_timeout_sec  .5=45 # short\n", None),
            (
                "# tool_timeout_sec = 5\n",
                Some("tool_timeout_sec = 600\n# tool_timeout_sec = 5\n"),
            ),
        ] {
            assert_eq!(
                codex_with_limit(&toml(before), 600),
                after.map(toml),
                "{before}"
            );
        }
        assert_eq!(codex_with_limit("[mcp_servers.x]\n", 600), None);
        assert_eq!(
            codex_with_limit("[mcp_servers.anycu]", 600).as_deref(),
            Some("[mcp_servers.anycu]\ntool_timeout_sec = 600")
        );
    }

    #[test]
    fn repair_covers_only_entries_of_another_copy() {
        let h = test_home(
            "stale",
            json!([]),
            "[\"--only-in\", \"t3-code\"]",
            "/old/anycu-mcp",
        );
        let all = status(MCP);
        let claude = get(&all, "claude-code");
        assert!(claude.connected && !claude.current);
        assert!(needs_repair(claude, MCP));
        // Own entry: T3 Code leaves it. Limited one of another copy: updated.
        assert!(!t3_needs_entry(claude, MCP));
        assert!(needs_repair(get(&all, "codex"), MCP) && t3_needs_entry(get(&all, "codex"), MCP));
        // No entry: never repaired, only connected by the user.
        assert!(!needs_repair(get(&all, "cursor"), MCP));
        assert!(t3_needs_entry(get(&all, "opencode"), MCP));
        // A command that isn't the bridge is the user's own.
        test_home("stale", json!([]), "[]", "/my/wrapper");
        assert!(status(MCP).iter().all(|a| !needs_repair(a, MCP)));
        let _ = std::fs::remove_dir_all(&h);
    }

    #[test]
    fn t3_row() {
        let row = |id: &str, name: &str, installed, limited: Option<bool>| AgentStatus {
            id: id.into(),
            name: name.into(),
            installed,
            connected: limited == Some(false),
            current: limited == Some(false),
            bypass_servers: Vec::new(),
            detail: None,
            color: None,
            entry: limited.map(|limited| Entry {
                command: MCP.into(),
                limited,
            }),
        };
        let t3 = |claude, codex, opencode_installed| {
            let all = [
                row("claude-code", "Claude Code", true, claude),
                row("codex", "Codex", true, codex),
                row("opencode", "OpenCode", opencode_installed, None),
                row("cursor", "Cursor", true, None),
            ];
            let s = t3_status(&all, true, MCP);
            (s.connected, s.current, s.detail)
        };
        assert_eq!(t3(None, None, false), (false, false, None));
        // Served by the agents' own connections alone: nothing to connect or disconnect.
        let (connected, current, _) = t3(Some(false), Some(false), false);
        assert!(!connected && current);
        assert_eq!(
            t3(Some(true), Some(false), true),
            (
                true,
                false,
                Some("Claude Code: only inside T3 Code. Codex: everywhere, through its own connection. OpenCode: not connected".into())
            )
        );
        assert!(t3(Some(true), Some(true), false).1);
    }

    #[test]
    fn jsonc() {
        let s = "{\n // c\n \"a\": \"x//y\", /* b */ \"b\": [1,2,],\n \"é\": 1,\n}";
        let v: Value = serde_json::from_str(&strip_jsonc(s)).unwrap();
        assert_eq!(v["a"], "x//y");
        assert_eq!(v["b"], json!([1, 2]));
        assert_eq!(v["é"], 1);
    }

    #[test]
    fn jsonc_insert() {
        let dir = std::env::temp_dir().join(format!("us-jsonc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        std::fs::write(
            &p,
            "// Zed settings\n// {not this}\n{\n  \"theme\": \"One\", // x\n}\n",
        )
        .unwrap();
        insert_into_jsonc(&p, "context_servers", &Shape::Zed.entry("/x")).unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(t.starts_with("// Zed settings"));
        let v: Value = serde_json::from_str(&strip_jsonc(&t)).unwrap();
        assert_eq!(v["context_servers"]["anycu"]["command"], "/x");
        assert_eq!(v["theme"], "One");
        assert!(insert_into_jsonc(&p, "context_servers", &Shape::Zed.entry("/x")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Found by fuzzing: files AnyCU wrote into, or over, though it had not understood them.
    #[test]
    fn a_file_of_another_shape_is_left_alone() {
        let entry = Shape::McpServers.entry("/x");
        let add = |text: &str| {
            json_edited(text, |root| {
                servers_mut(root, "mcpServers")?.insert("anycu".into(), entry.clone());
                Ok(())
            })
            .or_else(|_| jsonc_with(text, "mcpServers", &entry))
        };
        for text in [
            "[{\"a\": 1}]",
            "{\"mcpServers\": [\"mine\"]}",
            "{\"mcpServers\": \"mine\"}",
            "// a\r{\"a\": 1} // b\r x",
            "{\"a\": [,], // b\n}",
            "{\"a\": 1/**/2}",
            "{} /* a",
        ] {
            assert!(add(text).is_err(), "{text}");
        }
        assert!(add("{\"mcpServers\": null}").is_ok());
        // Codex: the entry is there, but not as a table AnyCU can add to; or only in a comment.
        for text in [
            "mcp_servers = { anycu = { command = \"/x\" } }\n",
            "# [mcp_servers.anycu]\n[mcp_servers.\"anycu\"]\ncommand = \"/x\"\n",
            "a = \"\"\"\n[mcp_servers.anycu]\n\"\"\"\n[mcp_servers.\"anycu\"]\ncommand = \"/x\"\n",
        ] {
            assert_eq!(codex_with_tools(text), None, "{text}");
            assert_eq!(codex_with_limit(text, 600), None, "{text}");
            assert!(codex_with_t3_env(text).is_err(), "{text}");
        }
        // Its tools are there, written another way: one of them twice, and Codex refuses the file.
        for tools in [
            "tools.click.approval_mode = \"ask\"",
            "[mcp_servers.anycu.tools]\nclick = { approval_mode = \"ask\" }",
            " [ mcp_servers . anycu . tools . click ]",
            "[mcp_servers.anycu.tools.\"click\"]",
        ] {
            let text = format!("[mcp_servers.anycu]\ncommand = \"/x\"\n{tools}\n");
            assert_eq!(codex_with_tools(&text), None, "{text}");
        }
    }

    /// Found by fuzzing: a number of the user's own came back as the one next to it.
    #[test]
    fn numbers_stay_what_they_were() {
        let out = json_edited("{\"a\": 5111111111111111111111}", |_| Ok(())).unwrap();
        assert_eq!(out, "{\n  \"a\": 5.111111111111111e+21\n}\n");
    }

    #[test]
    fn notify_wrap_and_unwrap() {
        let mcp = "/Applications/AnyCU.app/Contents/MacOS/anycu-mcp";
        let toml = "# keep\nnotify = [\"/Sky/Client\", \"turn-ended\"]\nmodel = \"m\"\n\n[mcp_servers.x]\nx = [\"no\"]\n";
        let Notify::Set(_, v) = codex_notify(toml) else {
            panic!()
        };
        assert_eq!(v, ["/Sky/Client", "turn-ended"]);
        let w = codex_notify_wrapped(toml, mcp).unwrap();
        let wv: Vec<String> = serde_json::from_str(&w).unwrap();
        assert_eq!(
            wv,
            [mcp, "turn-ended", "--then", "/Sky/Client", "turn-ended"]
        );
        assert_eq!(unwrap_notify(&wv).unwrap(), ["/Sky/Client", "turn-ended"]);
        // Wrapping again doesn't nest (an older copy of the bridge is replaced).
        let again = format!("notify = {w}\n");
        let w2: Vec<String> =
            serde_json::from_str(&codex_notify_wrapped(&again, "/new/anycu-mcp").unwrap()).unwrap();
        assert_eq!(
            w2,
            [
                "/new/anycu-mcp",
                "turn-ended",
                "--then",
                "/Sky/Client",
                "turn-ended"
            ]
        );
        // Someone else's notify is never unwrapped.
        assert!(unwrap_notify(&["/Sky/Client".into(), "turn-ended".into()]).is_none());
        // A notify in a table isn't the setting, but it isn't edited around either.
        assert_eq!(codex_notify("[t]\nnotify = [\"x\"]\n"), Notify::Unreadable);
    }

    #[test]
    fn notify_keys() {
        // A quoted key is the same key: found and replaced, never a second notify.
        for t in [
            "\"notify\" = [\"/x\"]\nmodel = \"m\"\n",
            "'notify'=[\"/x\"]\nmodel = \"m\"\n",
        ] {
            assert_eq!(
                codex_notify(t),
                Notify::Set(0..t.find('m').unwrap(), vec!["/x".into()])
            );
            let on = codex_notify_edit(t, true, "/U/anycu-mcp").unwrap();
            assert_eq!(
                on,
                "notify = [\"/U/anycu-mcp\",\"turn-ended\",\"--then\",\"/x\"]\nmodel = \"m\"\n"
            );
            assert_eq!(
                codex_notify_edit(&on, false, "").unwrap(),
                "notify = [\"/x\"]\nmodel = \"m\"\n"
            );
        }
        // Forms AnyCU doesn't edit: left alone.
        for t in [
            "notify = [\n  \"/x\",\n]\n",
            "notify = [\"/x\"] # mine\n",
            "notify = ['/x']\n",
            "\"notify\" = [\n\"/x\"]\n",
        ] {
            assert_eq!(codex_notify(t), Notify::Unreadable, "{t}");
            assert!(codex_notify_edit(t, true, "/U/anycu-mcp").is_none());
        }
        // Other keys that start with "notify" aren't the setting.
        let t = "notify_sound = true\n[tui]\nnotifications = true\n";
        assert_eq!(codex_notify(t), Notify::Absent);
        assert!(
            codex_notify_edit(t, true, "/U/anycu-mcp")
                .unwrap()
                .starts_with("notify = [\"/U/anycu-mcp\",\"turn-ended\"]\nnotify_sound")
        );
        // A file that already has two top-level notify lines is never written.
        let two = "notify = [\"/a\"]\n\"notify\" = [\"/b\"]\n";
        assert!(codex_notify_edit(two, true, "/U/anycu-mcp").is_none());
        // Taking out: only AnyCU's wrapper.
        assert!(codex_notify_edit("notify = [\"/a\"]\n", false, "").is_none());
        assert!(codex_notify_edit("model = \"m\"\n", false, "").is_none());
    }

    #[test]
    fn notify_anywhere_else_is_left_alone() {
        // A `notify` line the top-level scan can't place (after a line starting with `[`
        // inside a multi-line string or a nested array, inside a string, in a table, under
        // an escaped or dotted key, or as a table): nothing is written (a second
        // notify would stop Codex from loading its config).
        for t in [
            "desc = \"\"\"\n[not a table]\n\"\"\"\nnotify = [\"/a\"]\n",
            "desc = '''\n[x]\n'''\nnotify = [\"/a\"]\n",
            "x = [\n  [1, 2],\n]\nnotify = [\"/a\"]\n",
            "desc = \"\"\"\nnotify = [\"/a\"]\n\"\"\"\nmodel = \"m\"\n",
            "\"notif\\u0079\" = [\"/a\"]\n",
            "notify.x = 1\n",
            "[notify]\nx = 1\n",
            "[tui]\nnotify = [\"/y\"]\n",
            "notify = [\"/a\"]\n[tui]\nnotify = [\"/y\"]\n",
        ] {
            assert_eq!(codex_notify(t), Notify::Unreadable, "{t}");
            assert!(codex_notify_edit(t, true, "/U/anycu-mcp").is_none(), "{t}");
            assert!(codex_notify_edit(t, false, "").is_none(), "{t}");
            assert!(codex_notify_wrapped(t, "/U/anycu-mcp").is_none(), "{t}");
        }
        // A second top-level notify next to a wrapper of ours: not taken out.
        let t = "notify = [\"/U/anycu-mcp\",\"turn-ended\"]\n\"notify\" = [\"/y\"]\n";
        assert!(codex_notify_edit(t, false, "").is_none());
    }

    #[test]
    fn own_wrapper_always_comes_out() {
        // AnyCU's own wrapper is taken out even when other `notify`-like lines (in
        // tables, after a multi-line string) make `codex_notify` refuse to add or change
        // it: otherwise it stays behind, and the user's notify stops once AnyCU is
        // moved or deleted.
        let w =
            "notify = [\"/A/anycu-mcp\",\"turn-ended\",\"--then\",\"/usr/local/bin/notifier\"]\n";
        let bare = "notify = [\"/A/anycu-mcp\",\"turn-ended\"]\n";
        for (before, after) in [
            ("", "[mcp_servers.notify]\ncommand = \"/n\"\n"),
            ("", "[profiles.x]\nnotify = [\"/p\"]\n"),
            ("", "[tui]\nnotify = [\"/y\"]\n"),
            ("desc = \"\"\"\nnotify\n\"\"\"\n", "[a.notify]\n"),
            ("desc = '''x'''\n", ""),
        ] {
            let t = format!("model = \"m\"\n{before}{w}{after}");
            assert_eq!(codex_notify(&t), Notify::Unreadable, "{t}");
            assert!(codex_notify_edit(&t, true, "/B/anycu-mcp").is_none(), "{t}");
            assert_eq!(
                codex_notify_edit(&t, false, "").unwrap(),
                format!("model = \"m\"\n{before}notify = [\"/usr/local/bin/notifier\"]\n{after}"),
                "{t}"
            );
            let t = format!("model = \"m\"\n{before}{bare}{after}");
            assert_eq!(
                codex_notify_edit(&t, false, "").unwrap(),
                format!("model = \"m\"\n{before}{after}"),
                "{t}"
            );
        }
        // A wrapper nested by an older copy comes out whole.
        let t = "notify = [\"/A/anycu-mcp\",\"turn-ended\",\"--then\",\"/B/anycu-mcp\",\"turn-ended\",\"--then\",\"/n\"]\n";
        assert_eq!(
            codex_notify_edit(t, false, "").unwrap(),
            "notify = [\"/n\"]\n"
        );
        // Never edited: a wrapper-looking line inside a multi-line string, after a `[`
        // line the top-level scan stops at, next to a second or dotted top-level notify,
        // or in a form that isn't a one-line array of basic strings.
        for t in [
            format!("desc = \"\"\"\n{w}\"\"\"\n"),
            format!("desc = '''\n{w}'''\n"),
            format!("desc = \"\"\"\n[x]\n\"\"\"\n{w}"),
            format!("{w}notify.x = 1\n"),
            format!("{w}{bare}"),
            "notify = [\"/A/anycu-mcp\", # c\n\"turn-ended\"]\n".to_string(),
            "notify = ['/A/anycu-mcp','turn-ended']\n".to_string(),
        ] {
            assert!(codex_notify_edit(&t, false, "").is_none(), "{t}");
        }
        assert!(in_multiline_string("a = \"\"\"\n'''\n"));
        assert!(!in_multiline_string("a = \"\"\"\n'''\n\"\"\"\n"));
        assert!(!in_multiline_string("a = '''x\"\"\"y'''\n"));
    }

    #[test]
    fn turn_end_flag_matches_hook() {
        let mcp = "/A/anycu-mcp";
        let entry = |args: Value| json!({"mcpServers": {"anycu": {"command": mcp, "args": args}}});
        let hook = json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": turn_end_command(mcp)}]}]}});
        let other = json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "'/old/anycu-mcp' turn-ended"}]}]}});
        let flag = entry(json!(["--turn-end-hook"]));
        let none = entry(json!([]));
        assert!(claude_turn_end_consistent(Some(&flag), Some(&hook), mcp));
        assert!(claude_turn_end_consistent(Some(&none), None, mcp));
        // Flag without the hook (removed by hand, or another copy's): reconnect.
        assert!(!claude_turn_end_consistent(Some(&flag), None, mcp));
        assert!(!claude_turn_end_consistent(Some(&flag), Some(&other), mcp));
        // Hook without the flag: reconnect too.
        assert!(!claude_turn_end_consistent(Some(&none), Some(&hook), mcp));

        let entry =
            |args: &str| format!("[mcp_servers.anycu]\ncommand = \"{mcp}\"\nargs = {args}\n");
        let wrapped = format!("notify = [\"{mcp}\",\"turn-ended\",\"--then\",\"/x\"]\n");
        let flag = entry("[\"--turn-end-hook\"]");
        let none = entry("[]");
        assert!(codex_turn_end_consistent(&format!("{wrapped}{flag}"), mcp));
        assert!(codex_turn_end_consistent(&none, mcp));
        assert!(codex_turn_end_consistent(
            &format!("notify = [\"/x\"]\n{none}"),
            mcp
        ));
        // Flag but no wrapper, someone else's notify, an older bridge's wrapper, or a
        // notify AnyCU can't read.
        assert!(!codex_turn_end_consistent(&flag, mcp));
        assert!(!codex_turn_end_consistent(
            &format!("notify = [\"/x\"]\n{flag}"),
            mcp
        ));
        assert!(!codex_turn_end_consistent(
            &format!("notify = [\"/old/anycu-mcp\",\"turn-ended\"]\n{flag}"),
            mcp
        ));
        assert!(!codex_turn_end_consistent(
            &format!("notify = [\n\"/x\"]\n{flag}"),
            mcp
        ));
        // Wrapper without the flag.
        assert!(!codex_turn_end_consistent(&format!("{wrapped}{none}"), mcp));
        // A wrapper `codex_notify` won't edit (next to a `[mcp_servers.notify]` table) isn't
        // the hook, so a flag is stale; without the flag it's still a leftover that
        // connecting again takes out.
        let table = "[mcp_servers.notify]\ncommand = \"/n\"\n";
        assert!(!codex_turn_end_consistent(
            &format!("{wrapped}{flag}{table}"),
            mcp
        ));
        assert!(!codex_turn_end_consistent(
            &format!("{wrapped}{none}{table}"),
            mcp
        ));
        assert!(codex_turn_end_consistent(&format!("{none}{table}"), mcp));
        // An older copy's wrapper without the flag: a leftover too.
        assert!(!codex_turn_end_consistent(
            &format!("notify = [\"/old/anycu-mcp\",\"turn-ended\"]\n{none}"),
            mcp
        ));
    }

    #[test]
    fn turn_end_groups() {
        let ours = json!({"hooks": [{"type": "command", "command": "'/A/anycu-mcp' turn-ended"}]});
        assert!(is_turn_end_group(&ours));
        assert!(!is_turn_end_group(
            &json!({"hooks": [{"type": "command", "command": "say turn-ended"}]})
        ));
        assert!(!is_turn_end_group(&json!({"hooks": []})));
    }
    #[test]
    fn codex_cmd() {
        let t = "[mcp_servers.anycu]\ncommand = \"/A/u-mcp\"\nargs = []\n\n[mcp_servers.anycu.tools.click]\n";
        assert_eq!(codex_command(t).as_deref(), Some("/A/u-mcp"));
    }

    #[test]
    fn shapes() {
        assert_eq!(
            Shape::OpenCode.command_of(&Shape::OpenCode.entry("/x")),
            "/x"
        );
        assert_eq!(Shape::Zed.command_of(&Shape::Zed.entry("/x")), "/x");
        assert_eq!(Shape::VsCode.command_of(&Shape::VsCode.entry("/x")), "/x");
    }

    /// Every agent with a JSON file: found by its app or command, connected in the file its maker
    /// documents (docs/agents.md) and in no other, the user's own servers kept, and taken out again.
    #[test]
    fn each_agent_connects_in_its_own_file() {
        let plain = json!({"command": MCP, "args": []});
        let copilot = json!({"type": "stdio", "command": MCP, "args": [], "tools": ["*"]});
        let muse = json!({"transport": "stdio", "command": MCP, "args": [], "mode": "optional"});
        let opencode = json!({"type": "local", "command": [MCP], "enabled": true});
        let zed = json!({"source": "custom", "command": MCP, "args": [], "env": {}});
        let claude = "Library/Application Support/Claude/claude_desktop_config.json";
        let cline = ".cline/data/settings/cline_mcp_settings.json";
        let windsurf = ".codeium/windsurf/mcp_config.json";
        let rows: &[(&str, &[&str], &str, &str, &Value)] = &[
            (
                "claude-desktop",
                &["Claude.app"],
                claude,
                "mcpServers",
                &plain,
            ),
            (
                "cursor",
                &["Grok Build.app", "Cursor.app", "grok", "cursor-agent"],
                ".cursor/mcp.json",
                "mcpServers",
                &plain,
            ),
            (
                "opencode",
                &["opencode", "OpenCode.app"],
                ".config/opencode/opencode.json",
                "mcp",
                &opencode,
            ),
            (
                "antigravity",
                &["Antigravity.app", "agy"],
                ".gemini/config/mcp_config.json",
                "mcpServers",
                &plain,
            ),
            (
                "gemini",
                &["gemini"],
                ".gemini/settings.json",
                "mcpServers",
                &plain,
            ),
            (
                "zed",
                &["Zed.app"],
                ".config/zed/settings.json",
                "context_servers",
                &zed,
            ),
            (
                "vscode",
                &["Visual Studio Code.app"],
                ".copilot/mcp-config.json",
                "mcpServers",
                &copilot,
            ),
            (
                "windsurf",
                &["Devin.app", "devin"],
                ".config/devin/mcp_config.json",
                "mcpServers",
                &plain,
            ),
            (
                "windsurf",
                &["Windsurf.app"],
                windsurf,
                "mcpServers",
                &plain,
            ),
            (
                "muse-code",
                &["muse"],
                ".config/muse/settings.json",
                "mcp_servers",
                &muse,
            ),
            (
                "kiro",
                &["Kiro.app", "kiro-cli"],
                ".kiro/settings/mcp.json",
                "mcpServers",
                &plain,
            ),
            (
                "amp",
                &["amp"],
                ".config/amp/settings.json",
                "amp.mcpServers",
                &plain,
            ),
            (
                "droid",
                &["droid"],
                ".factory/mcp.json",
                "mcpServers",
                &plain,
            ),
            (
                "warp",
                &["Warp.app"],
                ".warp/.mcp.json",
                "mcpServers",
                &plain,
            ),
            ("cline", &["cline"], cline, "mcpServers", &plain),
        ];
        for a in json_agents() {
            assert!(rows.iter().any(|r| r.0 == a.id), "{} has no row here", a.id);
        }
        for (id, found_by, file, key, entry) in rows {
            for by in *found_by {
                let h = scratch("rows");
                assert!(!get(&status(MCP), id).installed, "{id}");
                let place = if by.ends_with(".app") {
                    "Applications"
                } else {
                    "bin"
                };
                std::fs::create_dir_all(h.join(place)).unwrap();
                std::fs::write(h.join(place).join(by), "").unwrap();
                assert!(get(&status(MCP), id).installed, "{id}: {by}");

                let a = json_agents().into_iter().find(|a| a.id == *id).unwrap();
                assert_eq!((a.path, a.shape.key()), (h.join(file), *key));
                let bridge = h.join("anycu-mcp");
                std::fs::write(&bridge, "").unwrap();
                let bridge = bridge.to_str().unwrap();
                let read = || read_json(&h.join(file)).unwrap();
                connect(id, bridge, 600).unwrap();
                let text = read()[*key]["anycu"].to_string().replace(bridge, MCP);
                assert_eq!(text, entry.to_string(), "{id}");
                assert_eq!(*id == "muse-code", read()["schema_version"] == 1, "{id}");
                assert!(get(&status(bridge), id).current, "{id}");
                let others = status(bridge).iter().filter(|a| a.entry.is_some()).count();
                assert_eq!(others, 1, "{id}");

                edit_json(&h.join(file), |root| {
                    root.insert("theme".into(), json!("x"));
                    servers_mut(root, key)?.insert("mine".into(), json!({"command": "/m"}));
                    Ok(())
                })
                .unwrap();
                disconnect(id).unwrap();
                assert_eq!(read()[*key], json!({"mine": {"command": "/m"}}), "{id}");
                assert_eq!(read()["theme"], "x");
                assert!(!get(&status(bridge), id).connected, "{id}");
                std::fs::remove_dir_all(&h).unwrap();
            }
        }
    }

    /// An agent whose file moved: the entry in the old one still counts, connecting adds the new
    /// one and keeps the old one right, and both come out.
    #[test]
    fn an_entry_in_an_older_versions_file() {
        for id in ["antigravity", "vscode", "windsurf"] {
            let h = scratch("moved");
            let bridge = h.join("anycu-mcp");
            std::fs::write(&bridge, "").unwrap();
            let bridge = bridge.to_str().unwrap();
            let a = json_agents().into_iter().find(|a| a.id == id).unwrap();
            let (old, shape) = a.old.clone().unwrap();
            let put = |command: &str| {
                edit_json(&old, |root| {
                    servers_mut(root, shape.key())?.insert("anycu".into(), shape.entry(command));
                    Ok(())
                })
                .unwrap();
            };
            let in_old = || json_entry(&servers_in(&old, shape), shape).map(|e| e.command);
            put(bridge);
            let all = status(bridge);
            let row = get(&all, id);
            assert!(
                row.connected && !row.current && !needs_repair(row, bridge),
                "{id}"
            );
            put("/old/anycu-mcp");
            assert!(needs_repair(get(&status(bridge), id), bridge), "{id}");
            connect(id, bridge, 600).unwrap();
            assert!(get(&status(bridge), id).current, "{id}");
            assert_eq!(in_old().as_deref(), Some(bridge), "{id}");
            disconnect(id).unwrap();
            assert!(
                in_old().is_none() && !get(&status(bridge), id).connected,
                "{id}"
            );

            // Only in the old file: disconnecting makes no new one. The user's own entry stays.
            std::fs::remove_file(&a.path).unwrap();
            put(bridge);
            disconnect(id).unwrap();
            assert!(in_old().is_none() && !a.path.exists(), "{id}");
            put("/my/wrapper");
            connect(id, bridge, 600).unwrap();
            assert_eq!(in_old().as_deref(), Some("/my/wrapper"), "{id}");
            std::fs::remove_dir_all(&h).unwrap();
        }
    }
}

/// Runs the real `claude` and `codex` commands against a scratch home:
/// `US_SCRATCH_HOME=/some/empty/dir cargo test -p anycu-runtime -- --ignored scratch_home`
#[cfg(test)]
mod scratch_home {
    use super::*;

    #[test]
    #[ignore = "runs the agents' CLIs; needs US_SCRATCH_HOME"]
    fn disconnect_and_hooks() {
        let h = PathBuf::from(std::env::var("US_SCRATCH_HOME").expect("US_SCRATCH_HOME"));
        // SAFETY: this ignored test runs alone (one test, single thread).
        unsafe { std::env::set_var("HOME", &h) };
        let mcp = "/Applications/AnyCU.app/Contents/MacOS/anycu-mcp";
        std::fs::create_dir_all(h.join(".codex")).unwrap();
        std::fs::create_dir_all(h.join(".claude")).unwrap();
        std::fs::write(
            h.join(".claude.json"),
            json!({"mcpServers": {"anycu": {"type": "stdio", "command": mcp, "args": []},
                                  "other": {"type": "stdio", "command": "/bin/true", "args": []}}})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            h.join(".claude/settings.json"),
            json!({"permissions": {"allow": ["mcp__anycu", "Bash(ls:*)"]}}).to_string(),
        )
        .unwrap();
        let codex = format!(
            "# keep me\nmodel = \"m\"\n\n[mcp_servers.anycu]\ncommand = \"{mcp}\"\n\n[mcp_servers.computer-use]\ncommand = \"/x\"\n\n[mcp_servers.anycu.tools.click]\napproval_mode = \"approve\"\n"
        );
        std::fs::write(h.join(".codex/config.toml"), &codex).unwrap();

        // Only the agent named is disconnected.
        disconnect("claude-code").unwrap();
        let claude = read_json(&h.join(".claude.json")).unwrap();
        assert!(claude["mcpServers"].get("anycu").is_none());
        assert!(claude["mcpServers"].get("other").is_some());
        let allow = read_json(&h.join(".claude/settings.json")).unwrap();
        assert_eq!(allow["permissions"]["allow"], json!(["Bash(ls:*)"]));
        assert_eq!(
            std::fs::read_to_string(h.join(".codex/config.toml")).unwrap(),
            codex
        );

        // Codex loses AnyCU (and its tool settings), keeps the rest.
        disconnect("codex").unwrap();
        let after = std::fs::read_to_string(h.join(".codex/config.toml")).unwrap();
        assert!(!after.contains("anycu"), "{after}");
        assert!(after.contains("# keep me") && after.contains("[mcp_servers.computer-use]"));
        assert!(repair(mcp, 600).is_empty());

        // Turn-end hooks: added next to the entry, removed with it, the user's own kept.
        let sky = "notify = [\"/Sky/Client\", \"turn-ended\"]\nmodel = \"m\"\n";
        std::fs::write(h.join(".codex/config.toml"), sky).unwrap();
        codex_set_notify(true, mcp).unwrap();
        let on = std::fs::read_to_string(h.join(".codex/config.toml")).unwrap();
        assert!(
            on.contains(&format!(
                "notify = [\"{mcp}\",\"turn-ended\",\"--then\",\"/Sky/Client\",\"turn-ended\"]"
            )),
            "{on}"
        );
        assert!(on.ends_with("model = \"m\"\n"));
        codex_set_notify(false, "").unwrap();
        let off = std::fs::read_to_string(h.join(".codex/config.toml")).unwrap();
        assert_eq!(
            off,
            "notify = [\"/Sky/Client\",\"turn-ended\"]\nmodel = \"m\"\n"
        );
        std::fs::write(
            h.join(".claude/settings.json"),
            json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "say done"}]}]}})
                .to_string(),
        )
        .unwrap();
        claude_set_stop_hook(true, mcp).unwrap();
        let s = read_json(&h.join(".claude/settings.json")).unwrap();
        assert_eq!(s["hooks"]["Stop"].as_array().unwrap().len(), 2);
        claude_set_stop_hook(true, mcp).unwrap(); // not added twice
        assert_eq!(
            read_json(&h.join(".claude/settings.json")).unwrap()["hooks"]["Stop"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(claude_set_stop_hook(false, "").unwrap());
        assert!(!claude_set_stop_hook(false, "").unwrap());
        let s = read_json(&h.join(".claude/settings.json")).unwrap();
        assert_eq!(
            s["hooks"]["Stop"],
            json!([{"hooks": [{"type": "command", "command": "say done"}]}])
        );

        // Hooks left without an `anycu` entry (removed by hand) are cleared at launch.
        claude_set_stop_hook(true, mcp).unwrap();
        std::fs::write(h.join(".codex/config.toml"), sky).unwrap();
        codex_set_notify(true, mcp).unwrap();
        let r = repair(mcp, 600);
        assert_eq!(r.len(), 2, "{r:?}");
        assert_eq!(
            std::fs::read_to_string(h.join(".codex/config.toml")).unwrap(),
            off
        );
        assert_eq!(
            read_json(&h.join(".claude/settings.json")).unwrap()["hooks"]["Stop"],
            json!([{"hooks": [{"type": "command", "command": "say done"}]}])
        );
        assert!(repair(mcp, 600).is_empty());
    }
}
