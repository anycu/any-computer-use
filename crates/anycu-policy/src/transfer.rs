//! Settings as a file people read, share and bring back: Export and Import. Pure: what an
//! import would change is worked out here, shown to the user, and applied by the caller like
//! every other change (`set_settings`).

use crate::{SETTINGS_VERSION, Settings, settings::bring_up_to_date, settings::rule_for};
use serde::Serialize;
use serde_json::Value;

/// The settings as readable JSON. The agents' rules and colours bind names to programs on this
/// Mac: left out unless `agents`.
pub fn export(s: &Settings, agents: bool) -> String {
    let mut v = serde_json::to_value(s).unwrap_or_default();
    if !agents && let Some(a) = v["agents"].as_object_mut() {
        a.shift_remove("rules");
        a.shift_remove("colors");
    }
    serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
}

/// One setting an import changes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    /// As in the file: `approvals.autonomy`.
    pub key: String,
    pub was: String,
    pub now: String,
}

/// What a file would do to the settings.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Import {
    /// The settings with the file's values in them.
    pub settings: Settings,
    pub changes: Vec<Change>,
    /// The rules that would be looser (`Settings::loosenings`).
    pub loosens: Vec<String>,
    /// Keys in the file this version doesn't know. They change nothing.
    pub unknown: Vec<String>,
}

/// Reads a settings file against `current`. A key the file doesn't have keeps its value.
/// `Err`: why it can't be used, in a sentence.
pub fn import(current: &Settings, text: &str) -> Result<Import, String> {
    let not_ours = || "This file isn't AnyCU settings. Nothing was changed.".to_string();
    let mut file: Value = serde_json::from_str(text).map_err(|_| not_ours())?;
    let mut new = serde_json::to_value(current).map_err(|e| e.to_string())?;
    let version = file["version"].as_u64().ok_or_else(not_ours)?;
    let groups = file.as_object().ok_or_else(not_ours)?;
    if !groups
        .keys()
        .any(|k| k != "version" && new.get(k).is_some())
    {
        return Err(not_ours());
    }
    if version > SETTINGS_VERSION as u64 {
        return Err(format!(
            "This file is from a newer AnyCU (settings version {version}; this one reads up to {SETTINGS_VERSION}). Update AnyCU, then import it. Nothing was changed."
        ));
    }
    // Today's layout is read as text: an error then says at which line.
    let read = if version == SETTINGS_VERSION as u64 {
        serde_json::from_str::<Settings>(text)
    } else {
        bring_up_to_date(&mut file);
        serde_json::from_value(file.clone())
    };
    let read = read.map_err(|e| {
        format!("This file has a value AnyCU can't read: {e}. Nothing was changed.")
    })?;
    // Two names for one app or agent: which rule counts would be a matter of order.
    if twice(read.apps.rules.keys()) || twice(read.agents.rules.keys()) {
        return Err("This file has two rules for one app or agent, with names that differ only in upper and lower case. Nothing was changed.".into());
    }
    // Brought up to date and into range on its own, so that an old file changes only what it holds.
    let mut read = read.sanitized();
    // Who a program is in words comes from the program itself when it connects, never from a file.
    for (name, r) in &mut read.agents.rules {
        let known = rule_for(&current.agents.rules, name).filter(|k| k.identity == r.identity);
        r.program = known.map(|k| k.program.clone()).unwrap_or_default();
    }
    let read = serde_json::to_value(read).map_err(|e| e.to_string())?;
    let mut unknown = Vec::new();
    unknown_keys(&file, &read, "", &mut unknown);

    let mut changes = Vec::new();
    for (group, keys) in new.as_object_mut().into_iter().flatten() {
        for (key, was) in keys.as_object_mut().into_iter().flatten() {
            let held = file[group].get(key).is_some();
            let now = &read[group][key];
            if held && was != now {
                changes.push(Change {
                    key: format!("{group}.{key}"),
                    was: shown(was),
                    now: shown(now),
                });
                *was = now.clone();
            }
        }
    }
    let settings: Settings = serde_json::from_value(new).map_err(|e| e.to_string())?;
    Ok(Import {
        loosens: current.loosenings(&settings),
        settings,
        changes,
        unknown,
    })
}

fn twice<'a>(names: impl Iterator<Item = &'a String>) -> bool {
    let mut seen = std::collections::HashSet::new();
    !names.map(|n| n.to_lowercase()).all(|n| seen.insert(n))
}

/// The keys of `file` that reading it as settings lost, as paths.
fn unknown_keys(file: &Value, read: &Value, path: &str, out: &mut Vec<String>) {
    let (Some(file), Some(read)) = (file.as_object(), read.as_object()) else {
        return;
    };
    for (k, v) in file {
        let path = format!("{path}{k}");
        match read.get(k) {
            Some(r) => unknown_keys(v, r, &format!("{path}."), out),
            None => out.push(path),
        }
    }
}

/// A value for a person: a word as it is, a list by its items, an agent with what it may do and
/// the program it is tied to.
fn shown(v: &Value) -> String {
    match v {
        Value::String(s) if s.is_empty() => "none".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "on" } else { "off" }.into(),
        Value::Array(a) if a.is_empty() => "none".into(),
        Value::Array(a) => a.iter().map(shown).collect::<Vec<_>>().join(", "),
        Value::Object(o) if o.is_empty() => "none".into(),
        Value::Object(o) => o
            .iter()
            .map(|(k, v)| match v {
                Value::Object(r) => format!(
                    "{k} ({}, {}, {}{}{})",
                    r.get("enabled").map_or("on".into(), shown),
                    r.get("max_tier").map_or("full".into(), shown),
                    r.get("identity")
                        .and_then(Value::as_str)
                        .unwrap_or("any program"),
                    if r.get("answers_in_chat") == Some(&Value::Bool(false)) {
                        ", no answers in chat"
                    } else {
                        ""
                    },
                    if r.get("answers_all_in_chat") == Some(&Value::Bool(true)) {
                        ", its chat may answer about paying too"
                    } else {
                        ""
                    }
                ),
                v => format!("{k}: {}", shown(v)),
            })
            .collect::<Vec<_>>()
            .join(", "),
        v => v.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AgentRule, Autonomy, NewAgents, Tier};

    fn mine() -> Settings {
        let mut s = Settings::default();
        s.apps.blocked = vec!["com.x".into()];
        s.agents.rules.insert(
            "Codex".into(),
            AgentRule {
                max_tier: Tier::See,
                identity: Some("team:A".into()),
                program: "~/codex (signed: codex, team A)".into(),
                ..Default::default()
            },
        );
        s.agents.colors.insert("codex".into(), 1);
        s
    }

    #[test]
    fn what_was_exported_changes_nothing() {
        for agents in [false, true] {
            let text = export(&mine(), agents);
            assert_eq!(text.contains("Codex"), agents);
            let i = import(&mine(), &text).unwrap();
            assert_eq!(i.settings, mine());
            assert!(i.changes.is_empty() && i.loosens.is_empty() && i.unknown.is_empty());
        }
    }

    #[test]
    fn a_partial_file_changes_only_what_it_holds() {
        let i = import(
            &mine(),
            r#"{"version": 7, "privacy": {"keep_days": 30, "max_screenshot_mb": 200}}"#,
        )
        .unwrap();
        let mut want = mine();
        want.privacy.keep_days = 30;
        assert_eq!(i.settings, want);
        assert_eq!(
            i.changes,
            [Change {
                key: "privacy.keep_days".into(),
                was: "7".into(),
                now: "30".into()
            }]
        );
        assert!(i.loosens.is_empty());
    }

    #[test]
    fn the_sheet_says_values_in_words() {
        for (value, words) in [
            (r#""""#, "none"),
            (r#""wait""#, "wait"),
            ("true", "on"),
            ("false", "off"),
            ("7", "7"),
            ("[]", "none"),
            (r#"["com.x", "com.y"]"#, "com.x, com.y"),
            ("{}", "none"),
            (r#"{"com.x": "see"}"#, "com.x: see"),
            (r#"{"A": {}}"#, "A (on, full, any program)"),
            (
                r#"{"A": {"answers_in_chat": false}}"#,
                "A (on, full, any program, no answers in chat)",
            ),
            (
                r#"{"A": {"answers_in_chat": true, "answers_all_in_chat": true}}"#,
                "A (on, full, any program, its chat may answer about paying too)",
            ),
        ] {
            assert_eq!(shown(&serde_json::from_str(value).unwrap()), words);
        }
    }

    #[test]
    fn a_looser_file_says_what_it_loosens_and_what_it_does_not_know() {
        let i = import(
            &mine(),
            r#"{"version": 7, "approvals": {"autonomy": "autonomous", "ask_for_magic": true},
                "apps": {"blocked": []}, "extra": {"a": 1},
                "advanced": {"browser_allowed_sites": ["files on this Mac"]}}"#,
        )
        .unwrap();
        assert_eq!(i.settings.approvals.autonomy, Autonomy::Autonomous);
        for what in ["fewer approvals", "unblock com.x", "files on this Mac"] {
            assert!(
                i.loosens.iter().any(|l| l.contains(what)),
                "{what}: {:?}",
                i.loosens
            );
        }
        let mut unknown = i.unknown;
        unknown.sort();
        assert_eq!(unknown, ["approvals.ask_for_magic", "extra"]);
    }

    #[test]
    fn agents_from_a_file_are_a_loosening() {
        let mut other = mine();
        other
            .agents
            .rules
            .insert("New".into(), AgentRule::default());
        other.agents.rules.get_mut("Codex").unwrap().identity = Some("team:B".into());
        let i = import(&mine(), &export(&other, true)).unwrap();
        for what in ["New", "Codex"] {
            assert!(
                i.loosens.iter().any(|l| l.contains(what)),
                "{what}: {:?}",
                i.loosens
            );
        }
        // The sheet says which program; what the file says about it in words is dropped.
        assert!(i.loosens.iter().any(|l| l.contains("team:B")));
        let now = &i.changes[0].now;
        assert!(now.contains("Codex (on, see, team:B)"), "{now}");
        other.agents.rules.get_mut("Codex").unwrap().program = "signed by Apple".into();
        let i = import(&mine(), &export(&other, true)).unwrap();
        assert_eq!(i.settings.agents.rules["Codex"].program, "");
        // Nor is an agent no program has used yet tied to one in silence.
        let mut unbound = mine();
        unbound.agents.rules.get_mut("Codex").unwrap().identity = None;
        let i = import(&unbound, &export(&mine(), true)).unwrap();
        assert!(i.loosens.iter().any(|l| l.contains("team:A")));
        // Their limits stay when the file has no agents.
        let i = import(&mine(), &export(&other, false)).unwrap();
        assert_eq!(i.settings.agents, mine().agents);
    }

    #[test]
    fn a_name_in_another_case_hides_nothing() {
        let mut now = mine();
        now.apps.rules.insert("com.apple.Notes".into(), Tier::See);
        let file = |rules: &str| format!(r#"{{"version": 7, "apps": {{"rules": {rules}}}}}"#);
        let i = import(&now, &file(r#"{"COM.apple.Notes": "type"}"#)).unwrap();
        assert!(
            i.loosens.iter().any(|l| l.contains("otes")),
            "{:?}",
            i.loosens
        );
        let both = r#"{"COM.apple.Notes": "type", "com.apple.Notes": "see"}"#;
        assert!(import(&now, &file(both)).unwrap_err().contains("two rules"));
        // An agent's limits too, also when the settings are set without a file.
        let mut new = mine();
        new.agents
            .rules
            .insert("CODEX".into(), AgentRule::default());
        assert!(
            mine()
                .loosenings(&new)
                .iter()
                .any(|l| l.contains("more access"))
        );
    }

    #[test]
    fn an_old_file_is_brought_up_to_date_and_touches_nothing_else() {
        let mut now = mine();
        now.browsers.tabs_in = crate::settings::TabsIn::OwnWindow;
        let old = r#"{"version": 3, "agents": {"allow_new_agents": false}, "privacy": {"keep_days": 9999}}"#;
        let i = import(&now, old).unwrap();
        assert_eq!(i.settings.agents.new_agents, NewAgents::Refuse);
        assert_eq!(i.settings.privacy.keep_days, 365);
        assert_eq!(i.settings.browsers.tabs_in, now.browsers.tabs_in);
        assert!(i.unknown.is_empty());
        assert_eq!(i.settings.version, SETTINGS_VERSION);
    }

    #[test]
    fn what_cannot_be_used_is_refused() {
        let no = |text: &str| import(&mine(), text).unwrap_err();
        let newer = no(&format!(
            r#"{{"version": {}, "general": {{}}}}"#,
            SETTINGS_VERSION + 1
        ));
        assert!(newer.contains("newer AnyCU"), "{newer}");
        for text in [
            "",
            "[]",
            "3",
            r#"{"a": 1}"#,
            r#"{"version": 1}"#,
            r#"{"version": "1.0", "general": {}}"#,
        ] {
            assert!(no(text).contains("isn't AnyCU settings"), "{text}");
        }
        for text in [
            r#"{"version": 7, "privacy": {"keep_days": "long"}}"#,
            r#"{"version": 7, "privacy": 3}"#,
        ] {
            assert!(no(text).contains("can't read"), "{text}");
        }
    }

    /// docs/settings.md names every key there is, no other, and its default.
    #[test]
    fn the_document_has_every_setting() {
        let doc = include_str!("../../../docs/settings.md");
        let written: Vec<(&str, &str)> = doc
            .lines()
            .filter_map(|l| {
                let mut cells = l.strip_prefix("| `")?.split(" | ");
                let key = cells.next()?.strip_suffix('`')?;
                Some((key, cells.next()?.trim_matches('`')))
            })
            .collect();
        let defaults = serde_json::to_value(Settings::default()).unwrap();
        let there: Vec<(String, String)> = defaults
            .as_object()
            .unwrap()
            .iter()
            .filter_map(|(group, keys)| Some((group, keys.as_object()?)))
            .flat_map(|(group, keys)| {
                keys.iter()
                    .map(move |(k, v)| (format!("{group}.{k}"), v.to_string()))
            })
            .collect();
        for (key, default) in &there {
            assert!(
                written.contains(&(key, default)),
                "docs/settings.md: {key}, default {default}"
            );
        }
        for (key, _) in &written {
            assert!(
                there.iter().any(|(k, _)| k == key),
                "docs/settings.md: no setting {key}"
            );
        }
        assert_eq!(written.len(), there.len(), "docs/settings.md: a key twice");
        assert!(doc.contains(&format!("\"version\": {SETTINGS_VERSION},")));
        assert!(doc.contains(&format!("now {SETTINGS_VERSION}.")));
    }
}
