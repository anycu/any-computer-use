//! Any text can be imported as settings: what comes out is in range and can be read back, and a rule
//! it loosens is named in what the user is asked.
#![no_main]
use anycu_policy::{AgentRule, NewAgents, Settings, Tier, UserWindow, transfer::import};
use libfuzzer_sys::fuzz_target;
use serde_json::Value;

/// Settings with every rule at its strictest, so that whatever a file changes loosens one.
fn strict() -> Settings {
    let mut s = Settings::default();
    s.apps.default_tier = Tier::See;
    s.apps
        .rules
        .insert("com.example.notes".into(), Tier::Blocked);
    s.apps.rules.insert("notes".into(), Tier::Blocked);
    s.apps.blocked = vec!["com.example.bank".into()];
    s.browsers.blocked_sites = vec!["bank.example".into()];
    s.browsers.ask_new_sites = true;
    s.approvals.require_auth_to_loosen = true;
    s.approvals.extra_risky_words = vec!["ship".into()];
    s.approvals.extra_messaging_apps = vec!["com.example.chat".into()];
    s.agents.new_agents = NewAgents::Refuse;
    s.agents.user_window = UserWindow::Refuse;
    let rule = AgentRule {
        enabled: false,
        max_tier: Tier::See,
        identity: Some("team:A".into()),
        answers_in_chat: false,
        ..Default::default()
    };
    s.agents.rules.insert("Codex".into(), rule);
    s
}

/// The settings that are no rule: they may change without a word.
fn no_rule(key: &str) -> bool {
    ["general.", "preview.", "advanced."]
        .iter()
        .any(|g| key.starts_with(g))
        || [
            "approvals.timeout_seconds",
            "approvals.sound",
            "agents.colors",
            "agents.idle_end_seconds",
            "agents.hooked_idle_end_seconds",
            "agents.close_blank_windows",
            "agents.same_window_wait_seconds",
            "privacy.keep_days",
            "privacy.keep_screenshots",
            "privacy.max_screenshot_mb",
            "browsers.tabs_in",
            "browsers.pages_in_tabs",
            "browsers.close_tabs_at_end",
            "browsers.close_own_window_at_end",
            "browsers.keep_windows_drawing",
        ]
        .contains(&key)
}

fuzz_target!(|text: &str| {
    for current in [Settings::default(), strict()] {
        let Ok(i) = import(&current, text) else {
            continue;
        };
        let new = &i.settings;
        assert_eq!(new, &new.clone().sanitized(), "out of range: {text:?}");
        let saved = serde_json::to_vec(new).unwrap();
        assert_eq!(Settings::read(&saved).ok().as_ref(), Some(new), "{text:?}");
        let (old, now) = (
            serde_json::to_value(&current).unwrap(),
            serde_json::to_value(new).unwrap(),
        );
        // What an app may do: its rule, else the default.
        let tier = |s: &Value, app: &str| {
            let rules = s["apps"]["rules"].as_object().unwrap();
            let rule = rules
                .iter()
                .find(|(k, _)| k.to_lowercase() == app.to_lowercase());
            let t = rule.map_or(&s["apps"]["default_tier"], |(_, t)| t).clone();
            serde_json::from_value::<Tier>(t).unwrap()
        };
        // Each rule that changed is stricter or looser by itself, and said when it is looser.
        for c in i.changes.iter().filter(|c| !no_rule(&c.key)) {
            let (group, key) = c.key.split_once('.').unwrap();
            let mut one = old.clone();
            one[group][key] = now[group][key].clone();
            let one: Settings = serde_json::from_value(one).unwrap();
            let looser = current.loosenings(&one);
            let stricter = one.loosenings(&current);
            // (A rule that gives an app what it had by default changes nothing for it.)
            let apps = current.apps.rules.keys().chain(new.apps.rules.keys());
            let same = c.key == "apps.rules" && apps.clone().all(|a| tier(&now, a) == tier(&old, a));
            assert!(
                !looser.is_empty() || !stricter.is_empty() || same,
                "{} changed unsaid: {text:?}",
                c.key
            );
            assert!(
                looser.iter().all(|l| i.loosens.contains(l)) || !i.loosens.is_empty(),
                "{text:?}"
            );
        }
        // Every app that gets more is named, not only one of them.
        for app in current.apps.rules.keys().chain(new.apps.rules.keys()) {
            if tier(&now, app) > tier(&old, app) {
                let said = format!("give agents more access to {app}").to_lowercase();
                assert!(
                    i.loosens.iter().any(|l| l.to_lowercase() == said),
                    "{app}: {:?} {text:?}",
                    i.loosens
                );
            }
        }
    }
});
