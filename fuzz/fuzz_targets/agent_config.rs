//! Adding AnyCU to an agent's configuration changes nothing else in it, and what comes out still
//! parses; taking it out gives back what was there. A file that can't be read is refused. What the
//! files say is judged by other parsers than AnyCU's.
#![no_main]
use anycu_runtime::fuzzing::*;
use libfuzzer_sys::fuzz_target;
use serde_json::{Value, json};
use toml::Table;

const MCP: &str = "/Applications/AnyCU.app/Contents/MacOS/anycu-mcp";

fn jsonc(text: &str) -> Option<Value> {
    let only_comments_and_commas = jsonc_parser::ParseOptions {
        allow_comments: true,
        allow_trailing_commas: true,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    };
    jsonc_parser::parse_to_serde_value(text, &only_comments_and_commas).ok()
}

fn json_file(key: &str, text: &str) {
    let entry = json!({"command": MCP, "args": []});
    let Some(with) = json_connected(text, key, &entry) else {
        return;
    };
    let before = if text.trim().is_empty() {
        Some(json!({}))
    } else {
        jsonc(text)
    };
    let before = before.unwrap_or_else(|| panic!("no JSON, and changed: {text:?}"));
    let mut wanted = before.clone();
    let root = wanted
        .as_object_mut()
        .unwrap_or_else(|| panic!("no object, and changed: {text:?}"));
    let servers = root.entry(key).or_insert(json!({}));
    let servers = servers
        .as_object_mut()
        .unwrap_or_else(|| panic!("{key} was replaced: {text:?}"));
    servers.insert("anycu".into(), entry);
    assert_eq!(
        jsonc(&with).as_ref(),
        Some(&wanted),
        "{text:?} became {with:?}"
    );
    // (A file with comments is taken care of by hand.)
    if let Some(out) = json_disconnected(&with, key) {
        wanted[key].as_object_mut().unwrap().shift_remove("anycu");
        assert_eq!(jsonc(&out), Some(wanted), "{with:?} became {out:?}");
    }
}

fn table(text: &str) -> Option<Table> {
    text.parse().ok()
}

/// (As text: "nan" equals itself there.)
fn same(a: &Table, b: &Table) -> bool {
    format!("{a:?}") == format!("{b:?}")
}

fn codex_file(text: &str) {
    let Some(before) = table(text) else { return };
    let ours = |t: &Table| {
        t.get("notify")
            .is_some_and(|n| n.to_string().contains("anycu-mcp"))
    };
    if !ours(&before)
        && let Some(on) = codex_notify(text, true, MCP)
    {
        let mut t = table(&on).unwrap_or_else(|| panic!("{text:?} became {on:?}"));
        assert!(ours(&t), "{on:?}");
        let off = codex_notify(&on, false, "").unwrap_or_else(|| panic!("stays in {on:?}"));
        let after = table(&off).unwrap_or_else(|| panic!("{on:?} became {off:?}"));
        // (An empty one starts no program, as none does: it isn't put back.)
        let mut before = before.clone();
        if before
            .get("notify")
            .and_then(|n| n.as_array())
            .is_some_and(|n| n.is_empty())
        {
            before.remove("notify");
        }
        assert!(same(&after, &before), "{text:?} came back as {off:?}");
        t.remove("notify");
        let mut rest = before.clone();
        rest.remove("notify");
        assert!(same(&t, &rest), "{text:?} became {on:?}");
    }
    let entry = |t: &Table| t.get("mcp_servers")?.get("anycu")?.as_table().cloned();
    if entry(&before).is_none() {
        return;
    }
    let done = codex_entry_completed(text);
    let mut after = table(&done).unwrap_or_else(|| panic!("{text:?} became {done:?}"));
    // Only these keys of the entry are AnyCU's to write.
    let mut before = before;
    for t in [&mut before, &mut after] {
        let e = t["mcp_servers"]["anycu"].as_table_mut().unwrap();
        for k in ["env_vars", "tool_timeout_sec", "tools"] {
            e.remove(k);
        }
    }
    assert!(same(&before, &after), "{text:?} became {done:?}");
}

fuzz_target!(|input: &str| {
    // The first character says which file it is.
    let mut chars = input.chars();
    let kind = chars.next();
    let text = chars.as_str();
    match kind {
        Some('m') => json_file("mcpServers", text),
        Some('z') => json_file("context_servers", text),
        Some('a') => json_file("amp.mcpServers", text),
        Some('c') => codex_file(text),
        // An entry as `codex mcp add` leaves it.
        Some('e') => codex_file(&format!(
            "{text}\n[mcp_servers.anycu]\ncommand = \"{MCP}\"\nargs = []\n"
        )),
        _ => {}
    }
});
