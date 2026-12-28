//! Uninstall AnyCU…: takes out what AnyCU wrote into other tools. The app does the rest (its
//! login item, its state folder and itself), and only when no agent points at it any more.

use crate::{agents, browser};
use serde::Serialize;

/// What an uninstall removes, in the words of its sheet.
pub(crate) fn plan(connected: &[String], chrome: bool, data: bool) -> Vec<String> {
    let mut out: Vec<String> = connected
        .iter()
        .map(|name| format!("Disconnects {name}"))
        .collect();
    if chrome {
        out.push("Removes the file that tells Chrome where AnyCU is".into());
    }
    out.push("Removes AnyCU from the apps that open at login".into());
    if data {
        out.push("Deletes your settings, activity and screenshots".into());
    }
    out.push("Quits AnyCU and moves it to the Trash".into());
    out
}

/// A step that failed.
#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct Failure {
    what: String,
    why: String,
    by_hand: String,
}

/// Disconnects every agent and removes Chrome's file, going on past a step that fails. Returns
/// whether no agent points at AnyCU any more, and what failed.
pub(crate) fn run() -> (bool, Vec<Failure>) {
    let mut failed: Vec<Failure> = agents::disconnect_all()
        .into_iter()
        .map(|(name, why)| Failure {
            what: format!("{name} is still connected."),
            why,
            by_hand: format!("Remove \"anycu\" from the MCP servers in {name}'s settings."),
        })
        .collect();
    let clear = failed.is_empty();
    if let Err(e) = browser::remove_host() {
        failed.push(Failure {
            what: "The file that tells Chrome where AnyCU is could not be removed.".into(),
            why: e.to_string(),
            by_hand: format!("Delete {}.", browser::host_file().display()),
        });
    }
    (clear, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sheet_names_what_goes() {
        let all = plan(&["Codex".into(), "Cursor".into()], true, true);
        assert_eq!(all.len(), 6);
        assert_eq!(all[..2], ["Disconnects Codex", "Disconnects Cursor"]);
        let least = plan(&[], false, false);
        assert_eq!(least.len(), 2);
        assert!(
            !least
                .iter()
                .any(|l| l.contains("Deletes") || l.contains("Chrome"))
        );
    }

    /// Files in a scratch home only; no agent's program is started (`agents::run`).
    #[test]
    fn everything_anycu_wrote_comes_out_of_a_scratch_home() {
        let h = agents::scratch("uninstall");
        let write = |p: &str, text: &str| {
            let p = h.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let read = |p: &str| std::fs::read_to_string(h.join(p)).unwrap();
        let mcp = "/Applications/AnyCU.app/Contents/MacOS/anycu-mcp";
        write(
            ".cursor/mcp.json",
            &format!(
                r#"{{"mcpServers": {{"anycu": {{"command": "{mcp}", "args": []}}, "mine": {{"command": "/m"}}}}}}"#
            ),
        );
        write(
            ".codex/config.toml",
            &format!(
                "notify = [\"{mcp}\",\"turn-ended\",\"--then\",\"/mine\"]\n\n[mcp_servers.anycu]\ncommand = \"{mcp}\"\nargs = [\"--turn-end-hook\"]\n"
            ),
        );
        // Entries only T3 Code uses come out too.
        write(
            ".config/opencode/opencode.json",
            &format!(
                r#"{{"mcp": {{"anycu": {{"type": "local", "command": ["{mcp}", "--only-in", "t3-code"]}}}}}}"#
            ),
        );
        std::fs::create_dir_all(h.join("Library/Application Support/Google/Chrome")).unwrap();
        browser::install_host(mcp).unwrap();
        assert!(browser::host_file().starts_with(&h) && browser::host_file().exists());
        assert_eq!(
            agents::connected_names(),
            ["Codex (and ChatGPT)", "Grok Build (Cursor)", "OpenCode"]
        );

        assert_eq!(run(), (true, vec![]));
        assert!(agents::connected_names().is_empty() && !browser::host_file().exists());
        assert!(read(".cursor/mcp.json").contains("mine"));
        assert!(read(".codex/config.toml").contains("notify = [\"/mine\"]"));
        for f in [
            ".cursor/mcp.json",
            ".codex/config.toml",
            ".config/opencode/opencode.json",
        ] {
            assert!(!read(f).contains("anycu"), "{f}: {}", read(f));
        }
        // A second time there is nothing to do, and nothing fails.
        assert_eq!(run(), (true, vec![]));

        // Claude Code's own command can't run here: named, and the rest still goes on.
        write(
            ".claude.json",
            &format!(r#"{{"mcpServers": {{"anycu": {{"command": "{mcp}", "args": []}}}}}}"#),
        );
        browser::install_host(mcp).unwrap();
        let (clear, failed) = run();
        assert!(!clear && failed.len() == 1, "{failed:?}");
        assert!(failed[0].what.contains("Claude Code") && !browser::host_file().exists());
        std::fs::remove_dir_all(&h).unwrap();
    }
}
