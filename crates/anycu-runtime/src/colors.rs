//! An agent's colour: its cursor, its chip and its Chrome tab group. Assigned once and kept in
//! the settings (`agents.colors`); the app and the tab groups both read it here.

use crate::Runtime;

/// (the app's colour, the nearest one Chrome has for a tab group)
pub(crate) type AgentColor = (&'static str, &'static str);

/// For a black-and-white brand: the user's own cursor is black, and white vanishes on paper.
const GRAPHITE: AgentColor = ("#6E7480", "grey");

/// Agents with the colour their brand uses as its accent, by words in their name, old names too. The first that matches counts.
const KNOWN: [(&str, AgentColor); 23] = [
    ("claude", ("#D97757", "orange")),
    ("codex", ("#6877FE", "blue")),
    ("chatgpt", ("#6877FE", "blue")),
    ("cursor", ("#F54E00", "orange")),
    ("grok", ("#F54E00", "orange")),
    ("t3", ("#6193FF", "blue")),
    ("opencode", GRAPHITE),
    ("antigravity", ("#3186FF", "blue")),
    ("gemini", ("#1A80FD", "blue")),
    ("zed", ("#1348DC", "blue")),
    ("vs code", ("#007ACC", "blue")),
    ("vscode", ("#007ACC", "blue")),
    ("visual studio code", ("#007ACC", "blue")),
    ("copilot", ("#007ACC", "blue")),
    ("devin", ("#317CFF", "blue")),
    ("windsurf", ("#317CFF", "blue")),
    ("muse", ("#0175F6", "blue")),
    ("kiro", ("#9046FF", "purple")),
    ("amp", ("#F34E3F", "red")),
    ("droid", ("#EF6F2E", "orange")),
    ("warp", GRAPHITE),
    ("cline", ("#6E56CF", "purple")),
    ("goose", GRAPHITE),
];

/// The brand's own colour of the agent with this name. Whole words only: "Amp" is not in "Example".
fn brand(name: &str) -> Option<AgentColor> {
    let words = |s: &str| {
        let s = s.split(|c: char| !c.is_alphanumeric());
        format!(
            " {} ",
            s.filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
        )
    };
    let name = words(&name.to_lowercase());
    let known = KNOWN.iter().find(|(k, _)| name.contains(&words(k)));
    known.map(|(_, c)| *c)
}

/// Everyone else's, in this order. `agents.colors` holds indices into it: never
/// reorder it.
const PALETTE: [AgentColor; 7] = [
    ("#3D5AFE", "blue"),
    ("#E5489B", "pink"),
    ("#8E5CF6", "purple"),
    ("#14B8A6", "cyan"),
    ("#E11D48", "red"),
    ("#F59E0B", "yellow"),
    ("#65A30D", "green"),
];

impl Runtime {
    /// The agent's colour. The first time: the first one the fewest other agents have.
    pub(crate) fn agent_color(&self, agent: &str) -> AgentColor {
        let name = agent.to_lowercase();
        if let Some(c) = brand(&name) {
            return c;
        }
        let known = self.settings().agents.colors.get(&name).copied();
        let i = known.unwrap_or_else(|| {
            let mut mine = 0;
            self.update_settings(|s| {
                let held = &s.agents.colors;
                let holders =
                    |i: &usize| held.values().filter(|c| *c % PALETTE.len() == *i).count();
                let free = (0..PALETTE.len()).min_by_key(holders).unwrap_or(0);
                mine = *s.agents.colors.entry(name).or_insert(free);
            });
            mine
        });
        PALETTE[i % PALETTE.len()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_agent_has_its_brands_colour() {
        for (names, color) in [
            (&["Claude", "Claude Code (other program)"][..], "#D97757"),
            (
                &[
                    "Codex",
                    "Codex (and ChatGPT)",
                    "ChatGPT",
                    "codex-mcp-client",
                ],
                "#6877FE",
            ),
            (
                &[
                    "Cursor",
                    "Grok Build",
                    "Grok Build (Cursor)",
                    "cursor-vscode",
                ],
                "#F54E00",
            ),
            (&["T3 Code"], "#6193FF"),
            (&["Antigravity"], "#3186FF"),
            (&["Gemini CLI"], "#1A80FD"),
            (&["Zed"], "#1348DC"),
            (
                &["VS Code", "VS Code (Copilot)", "Visual Studio Code"],
                "#007ACC",
            ),
            (
                &["Devin", "Windsurf", "Devin Desktop (Windsurf)"],
                "#317CFF",
            ),
            (&["Muse", "Muse Code"], "#0175F6"),
            (&["Kiro"], "#9046FF"),
            (&["Amp"], "#F34E3F"),
            (&["Droid", "Factory Droid"], "#EF6F2E"),
            (&["Cline", "Cline CLI"], "#6E56CF"),
            (&["OpenCode", "Warp", "Goose"], GRAPHITE.0),
        ] {
            for name in names {
                assert_eq!(brand(name).map(|c| c.0), Some(color), "{name}");
            }
        }
        for name in [
            "Example", "Museum", "Devinci", "T30", "Zedd", "Code", "Studio", "",
        ] {
            assert_eq!(brand(name), None, "{name}");
        }
        // Every agent AnyCU connects has one, and each group colour is one Chrome has.
        let dir = crate::agents::scratch("brands");
        for a in crate::agents::status("") {
            assert!(brand(&a.name).is_some(), "{}", a.name);
        }
        let _ = std::fs::remove_dir_all(dir);
        for (_, (_, group)) in KNOWN {
            assert!(["grey", "blue", "red", "purple", "orange"].contains(&group));
        }
    }

    /// An index kept from before an agent had its own colour changes nobody else's.
    #[test]
    fn an_index_of_a_now_known_agent_is_ignored() {
        let dir = std::env::temp_dir().join(format!("us-colors-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = Runtime::new_unsigned(&dir);
        rt.update_settings(|s| {
            s.agents.colors = [("zed".into(), 1), ("aider".into(), 2)].into();
        });
        assert_eq!(rt.agent_color("Zed").0, "#1348DC");
        assert_eq!(rt.agent_color("Aider"), PALETTE[2]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_agent_keeps_its_colour() {
        let dir = std::env::temp_dir().join(format!("us-colors-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = Runtime::new_unsigned(&dir);
        assert_eq!(rt.agent_color("Claude Code"), ("#D97757", "orange"));
        assert!(rt.settings().agents.colors.is_empty());
        // Everyone else: the next free one, then from the start again.
        for (i, name) in ["Aider", "b", "c", "d", "e", "f", "g", "h", "i"]
            .iter()
            .enumerate()
        {
            assert_eq!(rt.agent_color(name), PALETTE[i % 7], "{name}");
        }
        // A colour that came free is given out first.
        rt.update_settings(|s| {
            s.agents.colors.remove("c");
        });
        assert_eq!(rt.agent_color("j"), PALETTE[2]);
        // After a restart, whoever comes first.
        let rt = Runtime::new_unsigned(&dir);
        assert_eq!(rt.agent_color("d"), PALETTE[3]);
        assert_eq!(rt.agent_color("AIDER"), PALETTE[0]);
        // A connection carries it to the app.
        let run = rt.start_run("Aider", "aider");
        assert_eq!(rt.run_info(&run).unwrap().color, PALETTE[0].0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
