//! Tool calls: parse arguments → gate → policy → approval → window lease →
//! gate again → engine → log and events. Every action's result says what
//! changed and carries the rows of the window that changed since what the
//! agent last saw.

use crate::journal::Entry;
use crate::{Answer, RunInfo, Runtime, STOPPED};
use anycu_engine::{
    Access, Approved, Effect, EffectKind, Engine, EngineError, MouseButton, Outcome, SelectMode,
    Status, Surface, Target, TargetInfo, TerminalCheck, View,
};
use anycu_policy::{Check, Decision, FileEffect, FileOp, Need, Pays, Policy, TargetDesc, Terminal};
use anycu_protocol::Content;
use base64::Engine as _;
use serde_json::Value;
use std::time::{Duration, Instant};

pub(crate) mod brief;
pub(crate) mod handoff;
pub(crate) mod web;

use handoff::{Hand, Route, Stop, may_be_sign_in};

type Out = (Vec<Content>, bool);

fn err(msg: impl Into<String>) -> Out {
    (vec![Content::text(msg)], true)
}

fn ok(msg: impl Into<String>) -> Out {
    (vec![Content::text(msg)], false)
}

pub(crate) struct Args<'a>(pub(crate) &'a Value);

impl Args<'_> {
    fn str(&self, k: &str) -> Option<&str> {
        self.0.get(k).and_then(Value::as_str)
    }
    fn bool(&self, k: &str) -> bool {
        self.0.get(k).and_then(Value::as_bool).unwrap_or(false)
    }
    fn req(&self, k: &str) -> Result<&str, String> {
        self.str(k)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("Missing `{k}`."))
    }
    pub(crate) fn u32(&self, k: &str) -> Option<u32> {
        self.0.get(k).and_then(whole)
    }
    /// What to say when an argument has another type than `tool` takes. Ignored, a check the agent
    /// asked for would be left out (`"expect": 5`), or the action would go to something it didn't name.
    fn wrong_type(&self, tool: &str) -> Option<String> {
        static TOOLS: std::sync::LazyLock<Vec<Value>> =
            std::sync::LazyLock::new(anycu_protocol::tools);
        fn fits(v: &Value, takes: &Value) -> bool {
            let of = &takes["items"];
            match takes["type"].as_str() {
                Some("string") => v.is_string(),
                Some("boolean") => v.is_boolean(),
                Some("number") => v.is_number(),
                Some("integer") => whole(v).is_some(),
                Some("array") if of["type"] != "object" => match v {
                    Value::Array(a) => a.iter().all(|v| fits(v, of)),
                    one => of["type"] == "string" && one.is_string(),
                },
                // Nothing this tool knows, or the steps of a batch (judged one by one).
                _ => true,
            }
        }
        let takes = &TOOLS.iter().find(|t| t["name"] == tool)?["inputSchema"]["properties"];
        let (k, _) = (self.0.as_object()?.iter())
            .find(|(k, v)| !v.is_null() && !fits(v, &takes[k.as_str()]))?;
        let what = match takes[k.as_str()]["type"].as_str()? {
            "string" => "text",
            "boolean" => "true or false",
            "number" => "a number",
            "integer" => "a whole number",
            _ if takes[k.as_str()]["items"]["type"] == "integer" => "a list of whole numbers",
            _ => "a list of texts",
        };
        Some(format!("`{k}` takes {what}. Nothing was done."))
    }
    fn f64(&self, k: &str) -> Option<f64> {
        self.0.get(k).and_then(Value::as_f64)
    }
    fn strings(&self, k: &str) -> Vec<String> {
        match self.0.get(k) {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
            _ => vec![],
        }
    }
    fn u32s(&self, k: &str) -> Vec<u32> {
        match self.0.get(k) {
            Some(Value::Array(a)) => a.iter().filter_map(whole).collect(),
            _ => vec![],
        }
    }
    fn expect(&self) -> Option<&str> {
        self.str("expect").filter(|s| !s.trim().is_empty())
    }
    /// element_index, or x+y (with an optional prefix like "from_").
    fn target(&self, prefix: &str) -> Result<Option<Target>, String> {
        if let Some(i) = self.u32(&format!("{prefix}element_index")) {
            return Ok(Some(Target::Element(i)));
        }
        match (
            self.f64(&format!("{prefix}x")),
            self.f64(&format!("{prefix}y")),
        ) {
            (Some(x), Some(y)) => Ok(Some(Target::Point { x, y })),
            (None, None) => Ok(None),
            _ => Err(format!("Give both `{prefix}x` and `{prefix}y`.")),
        }
    }
}

/// A whole number, also written as 12.0 or "12".
fn whole(v: &Value) -> Option<u32> {
    let float = || v.as_f64().filter(|f| f.fract() == 0.0 && *f >= 0.0);
    v.as_u64()
        .or_else(|| float().map(|f| f as u64))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        .and_then(|n| n.try_into().ok())
}

fn need_of(tool: &str) -> (Need, &'static str) {
    match tool {
        "click" => (Need::Click, "click"),
        "scroll" => (Need::Click, "scroll"),
        "drag" => (Need::Click, "drag"),
        // A drag that stays inside one named element (`inside_control`), judged by its name.
        "drag_inside" => (Need::Click, "drag"),
        "select" => (Need::Click, "select"),
        "open_window" => (Need::Click, "open a window"),
        "perform_secondary_action" => (Need::Click, "use a control"),
        // AXConfirm acts like Return (it can submit or send).
        "confirm" => (Need::Type, "confirm"),
        "select_text" => (Need::Click, "select text"),
        "set_value" => (Need::Type, "change a value"),
        "type_text" => (Need::Type, "type"),
        "paste" => (Need::Type, "paste"),
        "press_key" => (Need::Type, "press a key"),
        _ => (Need::See, "look"),
    }
}

const ACTIONS: &[&str] = &[
    "click",
    "set_value",
    "type_text",
    "press_key",
    "scroll",
    "drag",
    "paste",
    "select_text",
    "perform_secondary_action",
    "select",
];

pub(crate) fn call(rt: &Runtime, run_id: &str, tool: &str, args: &Value) -> Out {
    let mut out = run_tool(rt, run_id, tool, args);
    // The page's own text as it is: no rows.
    if tool == "scroll" && Args(args).bool("collect") {
        return out;
    }
    // The last step, after every rule and the redaction: they judge the full text.
    let a = Args(args);
    let sought = a
        .str("text")
        .filter(|_| matches!(tool, "find" | "wait_for"));
    let rest = if is_appshot(rt, tool, &a) {
        "An Appshot holds no more; the app itself may still show it."
    } else {
        "find(text=…) shows the passage around some words; scroll(collect=true) returns the page's whole text in order."
    };
    brief::cut(&mut out.0, sought, rest);
    out
}

/// get_app_state("appshot"): the user's Appshot, not an app (while Appshots are on).
fn is_appshot(rt: &Runtime, tool: &str, a: &Args) -> bool {
    tool == "get_app_state"
        && a.str("app")
            .is_some_and(|x| x.trim().eq_ignore_ascii_case("appshot"))
        && !rt.settings().general.appshot_shortcut.is_empty()
}

fn run_tool(rt: &Runtime, run_id: &str, tool: &str, args: &Value) -> Out {
    let Some(run) = rt.run_info(run_id) else {
        return err("This session has ended.");
    };
    if run.state == crate::RunState::Stopped {
        return err(STOPPED);
    }
    if let Err(e) = rt.gate(run_id) {
        return err(e);
    }
    if tool != "list_apps" && locked(rt) {
        return err(LOCKED);
    }
    if let Err(e) = rt.admit(run_id, tool) {
        return err(e);
    }
    // (The user may have taken a while to answer.)
    if tool != "list_apps" && locked(rt) {
        return err(LOCKED);
    }
    if tool != "list_apps"
        && let Some(m) = permissions_pending(
            crate::permissions::control() != Access::None,
            // Screen Recording alone never stops a tool: macOS reports it granted only after the
            // app restarts, so "call again in a few seconds" would never end.
            true,
            Engine::has_per_app_access(),
            &ASKED,
            crate::request_accessibility,
            crate::request_screen_recording,
        )
    {
        return err(m);
    }
    let a = Args(args);
    if let Some(e) = a.wrong_type(tool) {
        return err(e);
    }
    match tool {
        _ if is_appshot(rt, tool, &a) => appshot(rt, &run),
        "list_apps" => list_apps(rt, &run),
        "get_app_state" => get_app_state(rt, &run, &a),
        "open_window" => open_window(rt, &run, &a),
        "find" => find(rt, &run, &a),
        "wait_for" => wait_for(rt, &run, &a),
        "batch" => batch(rt, &run, &a),
        t if ACTIONS.contains(&t) => {
            let r = act(rt, &run, tool, &a);
            rt.set_meta(&run.id, "status", r.status);
            (vec![Content::text(r.render(rt, &run))], r.is_error)
        }
        other => err(format!("Unknown tool \"{other}\".")),
    }
}

static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What to tell the agent while Accessibility or Screen Recording is not granted. The user
/// is asked for what is missing (once per run of the app: the system prompt is theirs to find).
fn permissions_pending(
    ax: bool,
    sr: bool,
    per_app: bool,
    asked: &std::sync::atomic::AtomicBool,
    ask_ax: fn() -> bool,
    ask_sr: fn() -> bool,
) -> Option<String> {
    let pane = crate::permissions::control_pane(per_app);
    let missing = match (ax, sr) {
        (true, true) => return None,
        (false, true) => pane.to_string(),
        (true, false) => "Screen Recording".into(),
        (false, false) => format!("{pane} and Screen Recording"),
    };
    if !asked.swap(true, std::sync::atomic::Ordering::SeqCst) {
        if !ax {
            ask_ax();
        }
        if !sr {
            ask_sr();
        }
    }
    // From 27.3 macOS shows no prompt for the first one: only AnyCU's own steps lead there.
    let how = if per_app && !ax {
        "Tell the user: AnyCU's Settings → General shows the steps to grant it."
    } else {
        "The user has been asked to grant it."
    };
    Some(format!(
        "AnyCU's {missing} permission is still pending. {how} Nothing was done. Call this tool again in a few seconds; don't end your turn yet."
    ))
}

/// get_app_state("appshot"): the Appshot the user last took, under the same rules as a
/// read of that app by this agent.
fn appshot(rt: &Runtime, run: &RunInfo) -> Out {
    let settings = rt.settings();
    let shot = rt.inner.appshot.lock().unwrap().clone();
    let Some(s) =
        shot.filter(|s| !Policy::for_program(&settings, &run.program).is_blocked(&s.bundle))
    else {
        return err(
            "There is no Appshot. The user takes one with AnyCU's Appshot shortcut or its menu bar button.",
        );
    };
    if let Err(e) = authorize(
        rt,
        run,
        &s.app,
        &s.bundle,
        "get_app_state",
        None,
        None,
        None,
        None,
    ) {
        return err(e);
    }
    let mins = s.at.elapsed().as_secs() / 60;
    let mut text = format!(
        "Appshot the user took of {} — \"{}\", {}. It is the picture and text of that window as it was then, not live, and its [N] numbers can't be used. To work in the app, call get_app_state(\"{}\").\n{}",
        s.app,
        s.title,
        if mins == 0 {
            "just now".to_string()
        } else {
            format!("{mins} min ago")
        },
        s.app,
        s.tree
    );
    if settings.privacy.redact_secrets {
        text = anycu_policy::redact(&text);
    }
    rt.log(
        &run.id,
        &run.agent,
        &s.app,
        "get_app_state",
        "Read the user's Appshot",
        "ok",
        None,
    );
    let mut content = vec![Content::text(text)];
    if let Some(jpeg) = s.jpeg.filter(|_| settings.advanced.screenshots_for_agents) {
        content.push(Content::Image {
            data: base64::engine::general_purpose::STANDARD.encode(&jpeg),
            mime_type: "image/jpeg".into(),
        });
    }
    (content, false)
}

fn join(a: &str, b: &str) -> String {
    if b.is_empty() {
        a.to_string()
    } else {
        format!("{a}\n{b}")
    }
}

fn list_apps(rt: &Runtime, run: &RunInfo) -> Out {
    let settings = rt.settings();
    let policy = Policy::for_program(&settings, &run.program);
    let scope = rt.scope();
    let limited = crate::permissions::control() == Access::Chosen;
    let mut lines = Vec::new();
    if limited {
        lines.push(
            "macOS limits AnyCU to the apps the user chose; the ones marked \"not allowed by macOS\" can't be used until the user adds them in System Settings → Privacy & Security → System & App Protection Override → AnyCU.".to_string(),
        );
    }
    let web = anycu_engine::apps::default_for_web()
        .filter(|a| anycu_policy::is_browser(&a.bundle_id))
        .map(|a| a.bundle_id);
    for app in rt.engine().list_apps() {
        if policy.is_blocked(&app.bundle_id) {
            continue;
        }
        if let Some(s) = &scope
            && !s.pids.is_empty()
            && !app.pid.is_some_and(|p| s.pids.contains(&p))
        {
            continue;
        }
        let tier = policy.tier(&app.bundle_id);
        lines.push(format!(
            "{} — {}{}{} · {}{}",
            app.name,
            app.bundle_id,
            if app.running { " (running)" } else { "" },
            if web
                .as_ref()
                .is_some_and(|w| w.eq_ignore_ascii_case(&app.bundle_id))
            {
                " (default browser)"
            } else {
                ""
            },
            tier.label().to_lowercase(),
            if limited && !Engine::may_control(&app.bundle_id) {
                " · not allowed by macOS"
            } else {
                ""
            }
        ));
    }
    if let Some(s) = rt
        .inner
        .appshot
        .lock()
        .unwrap()
        .as_ref()
        .filter(|s| !policy.is_blocked(&s.bundle))
    {
        lines.push(format!(
            "appshot — the user's Appshot of {}: get_app_state(\"appshot\")",
            s.app
        ));
    }
    ok(lines.join("\n"))
}

/// Applies the policy, asking the user when needed. `Err` is the refusal text.
#[allow(clippy::too_many_arguments)]
fn authorize(
    rt: &Runtime,
    run: &RunInfo,
    app_name: &str,
    bundle: &str,
    tool: &str,
    target: Option<&TargetInfo>,
    text: Option<&str>,
    key: Option<&str>,
    effect: Option<&Effect>,
) -> Result<(), String> {
    authorize_to(
        rt,
        run,
        app_name,
        bundle,
        tool,
        target,
        text,
        key,
        effect,
        None,
        None,
        None,
        Terminal::No,
    )
    .map_err(Stop::text)
}

/// `authorize` for an action whose typed text goes somewhere the card should name (`dest`), and
/// one in a place of the agent's own (`hand`: names the website of a payment; with whether the action
/// submits a sign-in form when it can be handed to the user). `pays`: see `Check::pays`; `terminal`:
/// `Check::terminal`.
#[allow(clippy::too_many_arguments)]
fn authorize_to(
    rt: &Runtime,
    run: &RunInfo,
    app_name: &str,
    bundle: &str,
    tool: &str,
    target: Option<&TargetInfo>,
    text: Option<&str>,
    key: Option<&str>,
    effect: Option<&Effect>,
    dest: Option<&str>,
    hand: Option<(&Hand, Option<bool>)>,
    pays: Option<Pays>,
    terminal: Terminal,
) -> Result<(), Stop> {
    let (need, verb) = need_of(tool);
    // A click or drag must name what it hits (a label, not just a container);
    // tools that work on containers by design (select, scroll) are fine.
    let desc = target.map(|t| TargetDesc {
        role: &t.role,
        label: &t.label,
        secure: t.secure,
        identified: !matches!(tool, "click" | "drag")
            || anycu_policy::is_identified(&t.role, &t.label)
            || anycu_policy::is_document_page(bundle, &t.role, t.document.as_deref()),
        in_web: t.in_web,
        paste: t.paste,
    });
    let effect = effect.map(|e| FileEffect {
        op: match e.kind {
            EffectKind::Move => FileOp::Move,
            EffectKind::Copy => FileOp::Copy,
            EffectKind::Trash => FileOp::Trash,
            EffectKind::DeleteNow => FileOp::DeleteNow,
            EffectKind::EmptyTrash => FileOp::EmptyTrash,
            EffectKind::Share => FileOp::Share,
        },
        items: &e.items,
        dest: e.dest.as_deref(),
        cross_volume: e.cross_volume,
        src_volume: e.src_volume.as_deref(),
        dest_volume: e.dest_volume.as_deref(),
        from_clipboard: e.from_clipboard,
    });
    // In a browser, what was sent to the same target over several calls is judged whole too.
    let ns = rt.ns(&run.id);
    let piece = match (tool, text, key) {
        ("type_text" | "paste" | "set_value", Some(t), _) => Some(t),
        (_, None, Some(k)) if k.chars().count() == 1 => Some(k),
        _ => None,
    };
    // (Added at once, so that a call running at the same time is judged with it.)
    let sent = piece.filter(|_| anycu_policy::is_browser(bundle)).map(|p| {
        let at = target.map(|t| format!("{} {}", t.role, t.label));
        (at.unwrap_or_default(), p)
    });
    let recent = sent.as_ref().and_then(|(at, p)| {
        let mut all = rt.inner.recent.lock().unwrap();
        remember(all.entry(ns.clone()).or_default(), at, p)
    });
    // (Reading the address takes a moment: only for the card that names it.)
    let is_pay = |l: &str| Policy::new(&rt.settings()).risk_of(l) == Some(anycu_policy::Risk::Pay);
    let site_now = || {
        hand.filter(|_| pays.is_some() || desc.is_some_and(|t| is_pay(t.label)))
            .and_then(|h| h.0.site())
    };
    let forget = || {
        rt.inner.recent.lock().unwrap().remove(&ns);
    };
    // The questions answered with yes so far (app access aside, which only opens the way).
    let mut answered: Vec<Decision> = vec![];
    // At most five rounds: app access, `Policy::check`'s own question, then paying and the
    // terminal, each unless it was that question (no other answer stands for them), then done.
    for _round in 0..5 {
        let settings = rt.settings();
        let site = site_now();
        let check = Check {
            agent: &run.agent,
            bundle_id: bundle,
            app_name,
            need,
            verb,
            target: desc,
            text,
            key,
            granted_this_run: rt.granted_once(&run.id, bundle),
            effect,
            dest,
            site: site.as_deref(),
            recent: recent.as_deref(),
            sign_in: hand.and_then(|h| h.1),
            pays,
            terminal,
            // Only the run that made the copy may paste it.
            agent_clipboard: rt.engine().clipboard_is_agents()
                && rt.clip_owner().as_deref() == Some(run.id.as_str()),
        };
        let policy = Policy::for_program(&settings, &run.program);
        let decision = if answered.is_empty() {
            policy.check(&check)
        } else {
            [policy.payment(&check), policy.terminal_decision(&check)]
                .into_iter()
                .flatten()
                .find(|d| !answered.contains(d))
                .unwrap_or(Decision::Allow)
        };
        let question = decision.clone();
        let (kind, title, detail) = match decision {
            Decision::Allow => return Ok(()),
            Decision::Deny { reason, hidden } => {
                // A refusal isn't sticky: the next text starts a new record.
                forget();
                if !hidden {
                    rt.log(
                        &run.id, &run.agent, app_name, tool, &reason, "refused", None,
                    );
                }
                return Err(Stop::No(reason));
            }
            Decision::Ask {
                kind,
                title,
                detail,
            } => (kind, title, detail),
        };
        let chat = policy.chat_may_answer(&check);
        if let (anycu_policy::AskKind::HandOff { .. }, Some((h, _))) = (&kind, hand) {
            h.ask(tool, kind, &title, &detail)?;
            answered.push(question);
            continue;
        }
        let fresh = rt.run_info(&run.id).unwrap_or_else(|| run.clone());
        let (answer, decision) = rt.ask(
            &fresh,
            app_name,
            bundle,
            kind.clone(),
            &title,
            &detail,
            chat,
        );
        let gave_up = answer == Answer::Deny && rt.gave_up(&run.id);
        if answer == Answer::Deny {
            // Nothing of this call was sent: its own piece leaves the record, and nothing else
            // does (another call of the session may have added to it meanwhile).
            if let Some((at, p)) = &sent
                && let Some(rec) = rt.inner.recent.lock().unwrap().get_mut(&ns)
            {
                unremember(rec, at, p);
            }
        } else if decision != crate::CHAT_YES
            && policy.sensitive_text(&check).as_ref() == Some(&question)
        {
            // Only the user's yes on the Mac to the question about it settles the record: an
            // approved number doesn't ask again on the next chunk. A yes to another question, or
            // one from the chat (the agent program's word), leaves what was sent on it.
            forget();
        }
        let why = if gave_up {
            format!(" {} Nothing was done.", crate::GAVE_UP)
        } else {
            String::new()
        };
        rt.log(
            &run.id,
            &run.agent,
            app_name,
            tool,
            &format!("{title}. {detail}{why}"),
            decision,
            None,
        );
        if gave_up {
            return Err(Stop::No(why.trim_start().into()));
        }
        if answer == Answer::Deny {
            return Err(Stop::No(format!(
                "The user declined: {title}. Nothing was done. Don't try another way to do this; ask the user if you need it."
            )));
        }
        // The card named the website: the payment goes there, or nowhere.
        if let Some(s) = &site
            && matches!(kind, anycu_policy::AskKind::Risky { .. })
            && site_now().as_ref() != Some(s)
        {
            return Err(Stop::No(format!(
                "The page is no longer on {s}, which the user was asked about. Nothing was done. Look at it again first."
            )));
        }
        if kind != anycu_policy::AskKind::AppAccess {
            answered.push(question);
        }
    }
    // Still asking after five rounds (e.g. the grant could not be saved): refuse.
    Err(Stop::No(
        "AnyCU could not confirm this action. Ask the user to check AnyCU's settings.".into(),
    ))
}

/// What one session recently sent to each target in a browser: target → the pieces, one a call.
pub(crate) type Recent = std::collections::HashMap<String, Vec<String>>;

/// The policy judges the last characters of what went to one target, this many.
const RECENT_CHARS: usize = 256;

/// Adds `piece` sent to `target` to the session's record (typing somewhere else in between does
/// not start it again). The joined text once it holds more than one call, its last
/// `RECENT_CHARS` characters, for the policy.
fn remember(rec: &mut Recent, target: &str, piece: &str) -> Option<String> {
    // shortcut: past 8 targets the record starts again, keep the newest if forms get longer.
    if rec.len() >= 8 && !rec.contains_key(target) {
        rec.clear();
    }
    let r = rec.entry(target.to_string()).or_default();
    // Older pieces go only while the ones before this piece still fill the window: this piece
    // may be taken off again (`unremember`), and then they are what was sent.
    let chars = |r: &[String]| r.iter().map(|p| p.chars().count()).sum::<usize>();
    while r.len() > 1 && chars(&r[1..]) >= RECENT_CHARS {
        r.remove(0);
    }
    r.push(piece.to_string());
    let all = r.concat();
    let n = all.chars().count();
    (r.len() > 1).then(|| all.chars().skip(n.saturating_sub(RECENT_CHARS)).collect())
}

/// Takes a call's `piece` off what was sent to `target` again, for a call that sent nothing.
/// Whatever other calls added, before or after it, stays.
fn unremember(rec: &mut Recent, target: &str, piece: &str) {
    if let Some(r) = rec.get_mut(target)
        && let Some(i) = r.iter().rposition(|p| p == piece)
    {
        r.remove(i);
        if r.is_empty() {
            rec.remove(target);
        }
    }
}

#[cfg(test)]
mod record_tests {
    use super::*;

    #[test]
    fn a_declined_call_takes_only_its_own_piece_off_the_record() {
        let mut rec = Recent::default();
        assert_eq!(remember(&mut rec, "card", "4242 4242 "), None);
        // The second half is declined: the first stays, and a retry is judged whole again.
        let whole = remember(&mut rec, "card", "4242 4242");
        assert_eq!(whole.as_deref(), Some("4242 4242 4242 4242"));
        unremember(&mut rec, "card", "4242 4242");
        assert_eq!(rec["card"], ["4242 4242 "]);
        assert_eq!(remember(&mut rec, "card", "4242 4242"), whole);
        // A call that ran meanwhile keeps what it added, also to another field.
        let mut rec = Recent::default();
        remember(&mut rec, "card", "1111 ");
        remember(&mut rec, "card", "4242 4242 ");
        remember(&mut rec, "name", "Ada");
        unremember(&mut rec, "card", "1111 ");
        assert_eq!(rec["card"], ["4242 4242 "]);
        assert_eq!(rec["name"], ["Ada"]);
        // The only piece of a field: the field leaves the record.
        unremember(&mut rec, "name", "Ada");
        assert!(!rec.contains_key("name"));
        // A declined piece longer than the window pushes nothing out of it.
        let mut rec = Recent::default();
        remember(&mut rec, "card", "4242 4242 ");
        let long = format!("{} 4242 4242 4242 4242", "x".repeat(300));
        assert!(remember(&mut rec, "card", &long).is_some());
        unremember(&mut rec, "card", &long);
        assert_eq!(
            remember(&mut rec, "card", "4242 4242").as_deref(),
            Some("4242 4242 4242 4242")
        );
        // What is kept stays bounded: older pieces go once newer ones fill the window.
        for _ in 0..50 {
            remember(&mut rec, "card", &"y".repeat(100));
        }
        assert!(rec["card"].len() <= 5, "{}", rec["card"].len());
    }
}

#[cfg(test)]
mod args_tests {
    use super::*;
    use serde_json::json;

    /// Found by fuzzing: 4294967297 was taken for 1, and 3.7 for 3.
    #[test]
    fn a_number_is_the_one_that_was_sent() {
        for v in [json!(12), json!(12.0), json!(" 12 ")] {
            let args = json!({"element_index": v, "element_indices": [v]});
            assert_eq!(Args(&args).wrong_type("select"), None);
            assert_eq!(Args(&args).u32("element_index"), Some(12));
            assert_eq!(Args(&args).u32s("element_indices"), [12]);
        }
        for v in [
            json!(4294967297u64),
            json!(3.7),
            json!(-1),
            json!("b"),
            json!([1]),
        ] {
            for args in [
                json!({"element_index": v}),
                json!({"element_indices": [1, v]}),
            ] {
                assert!(Args(&args).wrong_type("select").is_some(), "{args}");
            }
            assert_eq!(Args(&json!({"x": v})).u32("x"), None);
        }
    }

    /// `"expect": 5` clicked without the check the agent had asked for.
    #[test]
    fn an_argument_of_another_type_is_refused_not_ignored() {
        for tool in anycu_protocol::tools() {
            let name = tool["name"].as_str().unwrap();
            let takes = tool["inputSchema"]["properties"].as_object().unwrap();
            for k in takes.keys().filter(|k| *k != "steps") {
                let said = Args(&json!({k: {"a": 1}})).wrong_type(name);
                assert!(said.is_some_and(|s| s.contains(k)), "{name} {k}");
                assert_eq!(Args(&json!({k: null})).wrong_type(name), None);
            }
        }
        for (tool, args, fits) in [
            ("click", json!({"expect": 5}), false),
            ("click", json!({"expect": "5", "x": 1, "y": 2.5}), true),
            ("click", json!({"modifiers": "cmd"}), true),
            ("click", json!({"modifiers": ["cmd", 1]}), false),
            ("get_app_state", json!({"window": 1234}), false),
            ("get_app_state", json!({"full": "true"}), false),
            ("click", json!({"unheard_of": 5}), true),
        ] {
            assert_eq!(Args(&args).wrong_type(tool).is_none(), fits, "{args}");
        }
    }
}

#[cfg(test)]
mod recent_tests {
    #[test]
    fn return_pays_beside_a_button_that_pays_or_a_page_that_cannot_be_read() {
        assert_eq!(super::paying(Some(vec![])), None);
        let order = Some(vec!["Place order".to_string()]);
        assert_eq!(super::paying(order).as_deref(), Some("Place order"));
        assert_eq!(super::paying(None).as_deref(), Some(""));
        let two = ["Place order", "Donate", "Place order"].map(String::from);
        assert_eq!(
            super::paying(Some(two.into())).as_deref(),
            Some("Donate / Place order")
        );
        for (tool, key, text, yes) in [
            ("press_key", Some("return"), None, true),
            ("press_key", Some("cmd+enter"), None, true),
            ("press_key", Some("space"), None, false),
            ("type_text", None, Some("ada\n"), true),
            ("type_text", None, Some("ada"), false),
            // (These put the text in as it is.)
            ("paste", None, Some("ada\n"), false),
        ] {
            assert_eq!(
                super::presses_return(tool, key, text),
                yes,
                "{tool} {key:?} {text:?}"
            );
        }
    }

    #[test]
    fn both_ends_of_a_drag_carry_what_was_judged_at_a_pixel() {
        let judged = anycu_engine::TargetInfo {
            app: "X".into(),
            bundle_id: "x.app".into(),
            index: None,
            role: "AXButton".into(),
            label: "Delete".into(),
            secure: false,
            effect: None,
            in_web: false,
            paste: false,
            document: None,
        };
        let at = |t| super::at_pixel(t, Some(&judged));
        let pixel = Some(super::Target::Point { x: 1.0, y: 2.0 });
        assert_eq!(at(pixel), Some(("AXButton".into(), "Delete".into())));
        assert_eq!(at(Some(super::Target::Element(3))), None);
        assert_eq!(at(None), None);
    }

    #[test]
    fn a_button_that_pays_and_was_not_asked_about_is_refused() {
        let order = Some("Place order");
        assert!(super::pays_anew(None, order));
        assert!(super::pays_anew(order, Some("Pay $900")));
        for (asked, now) in [(order, order), (order, None), (None, None)] {
            assert!(!super::pays_anew(asked, now));
        }
    }

    #[test]
    fn the_record_joins_calls_to_one_target() {
        let mut r = Default::default();
        assert_eq!(super::remember(&mut r, "AXTextField Card", "4242"), None);
        assert_eq!(
            super::remember(&mut r, "AXTextField Card", "4242").as_deref(),
            Some("42424242")
        );
        // Another field has its own record, and typing there doesn't restart the first one's.
        assert_eq!(super::remember(&mut r, "AXTextField Name", "x"), None);
        assert_eq!(
            super::remember(&mut r, "AXTextField Card", "4242").as_deref(),
            Some("424242424242")
        );
        let long = "a".repeat(300);
        assert_eq!(
            super::remember(&mut r, "AXTextField Name", &long).map(|t| t.chars().count()),
            Some(256)
        );
    }
}

/// Accessibility actions agents may run through perform_secondary_action.
const SECONDARY_ACTIONS: &[&str] = &[
    "AXShowMenu",
    "AXIncrement",
    "AXDecrement",
    "AXConfirm",
    "AXCancel",
    "AXRaise",
    "AXPick",
    "AXPress",
    "AXScrollToVisible",
    "AXShowDefaultUI",
    "AXShowAlternateUI",
    "AXZoomWindow",
];

fn normalize_action(a: &str) -> String {
    let t: String = a
        .split([' ', '_', '-'])
        .map(|w| {
            let mut cs = w.chars();
            cs.next()
                .map(|f| f.to_uppercase().collect::<String>() + cs.as_str())
                .unwrap_or_default()
        })
        .collect();
    if t.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("ax")) {
        format!("AX{}", t.get(2..).unwrap_or_default())
    } else {
        format!("AX{t}")
    }
}

/// Typed text may not carry control characters (some act as Return or Enter).
/// `Engine::find_app`, except that when several running apps answer to the name, only the ones
/// this agent may use count: a blocked app (or one outside a test scope) never shows through an
/// ambiguity refusal, since refusals for it read exactly like "app not found". One left: that
/// one. None: not found. Several: the refusal names those.
fn find_app_checked(
    rt: &Runtime,
    run: &RunInfo,
    query: &str,
) -> Result<anycu_engine::AppInfo, EngineError> {
    match rt.engine().find_app(query) {
        Err(EngineError::Ambiguous {
            query: q,
            candidates,
        }) => {
            let settings = rt.settings();
            let policy = Policy::for_program(&settings, &run.program);
            let scope = rt.scope();
            let mut usable: Vec<_> = candidates
                .into_iter()
                .filter(|a| !policy.is_blocked(&a.bundle_id))
                .filter(|a| match &scope {
                    Some(s) if !s.pids.is_empty() => a.pid.is_some_and(|p| s.pids.contains(&p)),
                    _ => true,
                })
                .collect();
            match usable.len() {
                0 => Err(EngineError::AppNotFound(query.to_string())),
                1 => Ok(usable.remove(0)),
                _ => Err(EngineError::Ambiguous {
                    query: q,
                    candidates: usable,
                }),
            }
        }
        other => other,
    }
}

/// A menu path as agents write it: "Edit > Transformations > Make Upper Case" (also › or →).
fn menu_path(m: &str) -> Vec<String> {
    m.split(['>', '›', '→'])
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// `paste`'s `format`: text (default), markdown or html.
fn paste_format(a: &Args) -> Result<anycu_engine::PasteFormat, String> {
    match a.str("format").unwrap_or("text") {
        "text" | "plain" => Ok(anycu_engine::PasteFormat::Text),
        "markdown" | "md" => Ok(anycu_engine::PasteFormat::Markdown),
        "html" => Ok(anycu_engine::PasteFormat::Html),
        other => Err(format!(
            "Unknown format \"{other}\": use text, markdown or html."
        )),
    }
}

fn bad_control_chars(t: &str) -> bool {
    t.chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
}

/// Nothing runs while the Mac is locked, whoever locked it.
fn locked(_: &Runtime) -> bool {
    #[cfg(test)]
    if batch_tests::MAC_LOCKED.get() {
        return true;
    }
    anycu_engine::Engine::screen_locked()
}

const LOCKED: &str = "The Mac is locked. AnyCU does not work while the Mac is locked; wait for the user to unlock it.";

/// Engine query that pins the exact process when the app is running.
fn pin(app: &anycu_engine::AppInfo) -> String {
    app.pid
        .map(|p| format!("pid:{p}"))
        .unwrap_or_else(|| app.bundle_id.clone())
}

/// Error text, with hints pointing at the app the way the agent named it
/// (never another copy of the app, e.g. the user's own browser).
fn engine_err(
    rt: &Runtime,
    run: &RunInfo,
    app: &str,
    tool: &str,
    e: EngineError,
    qp: &str,
    query: &str,
) -> Out {
    let mut msg = e.to_string().replace(qp, query);
    // (`Runtime::log_entry` redacts what is logged.)
    rt.log(&run.id, &run.agent, app, tool, &msg, "failed", None);
    if rt.settings().privacy.redact_secrets {
        msg = anycu_policy::redact(&msg);
    }
    err(msg)
}

/// Checks the test scope (dev builds): the app's process, and in Finder the
/// folder shown. `Err` is the refusal text.
fn scope_check(
    rt: &Runtime,
    engine: &Engine,
    app: &anycu_engine::AppInfo,
    qp: &str,
    query: &str,
) -> Result<(), String> {
    let Some(s) = rt.scope() else { return Ok(()) };
    if !s.pids.is_empty() && !app.pid.is_some_and(|p| s.pids.contains(&p)) {
        return Err(anycu_policy::not_found(query));
    }
    if s.roots.is_empty() {
        return Ok(());
    }
    if let Some((folder, urls)) = engine.finder_scope(qp)
        && let Some(why) = finder_outside_scope(&s.roots, folder.as_deref(), &urls)
    {
        return Err(format!(
            "This Finder window ({}) is outside the folders this test session may use{why}. Go back to the test folder.",
            folder.unwrap_or_else(|| "an unknown folder".into()),
        ));
    }
    Ok(())
}

/// A browser window read through Accessibility: whether the agent may see the page whose rows
/// were just read (`web::pages_ok`). `Err` is the refusal text; the rows stay here.
fn page_check(
    rt: &Runtime,
    run: &RunInfo,
    engine: &Engine,
    app: &anycu_engine::AppInfo,
    qp: &str,
    query: &str,
) -> Result<(), String> {
    let urls =
        web::page_urls(rt, app, engine, qp, true).map_err(|e| e.to_string().replace(qp, query))?;
    web::pages_ok(rt, run, app, &urls)
}

/// Whether a Finder window showing `folder` with items at `urls` leaves the test scope's
/// `roots`. `Some` is the reason ("" when the folder itself is outside). The engine leaves
/// out the path bar's parents of the folder (`Engine::finder_scope`); a parent anywhere
/// else (a sidebar row) counts.
fn finder_outside_scope(roots: &[String], folder: Option<&str>, urls: &[String]) -> Option<String> {
    let inside = |p: &str| {
        roots
            .iter()
            .any(|r| p == r || p.starts_with(&format!("{}/", r.trim_end_matches('/'))))
    };
    if !folder.is_some_and(inside) {
        return Some(String::new());
    }
    urls.iter()
        .find(|u| !inside(u))
        .map(|u| format!(" (it shows {u})"))
}

/// Rows of a window: added, removed and changed since what the agent saw.
fn diff_rows(old: &[(String, String)], new: &[(String, String)]) -> Option<(Vec<String>, usize)> {
    use std::collections::HashMap;
    let before: HashMap<&str, &str> = old.iter().map(|(k, l)| (k.as_str(), l.as_str())).collect();
    let after: HashMap<&str, &str> = new.iter().map(|(k, l)| (k.as_str(), l.as_str())).collect();
    let mut out = Vec::new();
    for (k, l) in new {
        match before.get(k.as_str()) {
            None => out.push(format!("+ {}", l.trim_start())),
            Some(b) if b.trim_start() != l.trim_start() => {
                out.push(format!("~ {}", l.trim_start()))
            }
            _ => {}
        }
    }
    // Removed rows are told as element-index ranges, not text (a scrolled list drops many).
    let mut gone: Vec<u32> = old
        .iter()
        .filter(|(k, _)| !after.contains_key(k.as_str()))
        .filter_map(|(_, l)| {
            l.trim_start()
                .strip_prefix('[')?
                .split(']')
                .next()?
                .parse()
                .ok()
        })
        .collect();
    gone.sort_unstable();
    gone.dedup();
    let mut ranges: Vec<String> = Vec::new();
    let mut i = 0;
    while i < gone.len() {
        let mut j = i;
        while j + 1 < gone.len() && gone[j + 1] == gone[j] + 1 {
            j += 1;
        }
        ranges.push(if j == i {
            format!("[{}]", gone[i])
        } else {
            format!("[{}]–[{}]", gone[i], gone[j])
        });
        i = j + 1;
    }
    let total = out.len() + gone.len();
    if !ranges.is_empty() {
        out.push(format!("Removed: {}", ranges.join(", ")));
        // (the line counts once; every row counts in the total)
    }
    Some((out, total))
}

/// The rows to send after an action: what changed since the agent's last
/// view of the window, the whole tree when most of it changed, or a pointer
/// to get_app_state when the tree is very large.
fn view_text(rt: &Runtime, run: &RunInfo, v: &View, query: &str, skip: &[u32]) -> String {
    let prev = rt.swap_view(&run.id, v.wid, v.rows.clone());
    let Some(prev) = prev else {
        return format!("The window now:\n{}", v.tree);
    };
    // Rows already listed with the menu or sheet the action opened aren't listed twice.
    let listed = |key: &str| {
        key.split('<')
            .next()
            .and_then(|i| i.parse::<u32>().ok())
            .is_some_and(|i| skip.contains(&i))
    };
    let rows: Vec<(String, String)>;
    let now = if skip.is_empty() {
        &v.rows
    } else {
        rows = v.rows.iter().filter(|(k, _)| !listed(k)).cloned().collect();
        &rows
    };
    let Some((lines, n)) = diff_rows(&prev, now) else {
        return String::new();
    };
    if n == 0 {
        return String::new();
    }
    if n <= 40 && n * 2 <= v.rows.len().max(16) {
        return format!(
            "Changed rows ({n}; every other element_index still holds):\n{}",
            lines.join("\n")
        );
    }
    if v.tree.lines().count() <= 250 {
        return format!("The window changed a lot; all of it now:\n{}", v.tree);
    }
    rt.forget_view(&run.id, v.wid);
    format!("The window changed a lot ({n} rows); call get_app_state(\"{query}\") to see it.")
}

fn get_app_state(rt: &Runtime, run: &RunInfo, a: &Args) -> Out {
    let started = Instant::now();
    let query = match a.req("app") {
        Ok(q) => q,
        Err(e) => return err(e),
    };
    let app = match find_app_checked(rt, run, query) {
        Ok(app) => app,
        Err(e) => return err(e.to_string()),
    };
    if Policy::for_program(&rt.settings(), &run.program).is_blocked(&app.bundle_id) {
        return err(anycu_policy::not_found(query));
    }
    if let Some(s) = rt.scope()
        && !s.pids.is_empty()
        && !app.pid.is_some_and(|p| s.pids.contains(&p))
    {
        return err(anycu_policy::not_found(query));
    }
    if let Err(e) = authorize(
        rt,
        run,
        &app.name,
        &app.bundle_id,
        "get_app_state",
        None,
        None,
        None,
        None,
    ) {
        return err(e);
    }
    if let Err(e) = rt.gate(&run.id) {
        return err(e);
    }
    if locked(rt) {
        return err(LOCKED);
    }
    // The session's own tab in Chrome (through the extension), showing or not.
    match web::tab(rt, run, &app, a) {
        Ok(Some(t)) => return web::state(rt, run, a, &app, t, false),
        Ok(None) => {}
        Err(e) => return err(e),
    }
    let settings = rt.settings();
    let qp = pin(&app);
    let shots = settings
        .advanced
        .sends_screenshot(a.0.get("screenshot").and_then(Value::as_bool));
    let engine = rt.engine_for(&run.id);
    let state = match engine.get_app_state(&qp, a.str("window"), shots) {
        Ok(s) => s,
        Err(e) => {
            return engine_err(rt, run, &app.name, "get_app_state", e, &qp, query);
        }
    };
    rt.set_meta(&run.id, "status", "observed");
    rt.set_window_meta(
        &run.id,
        &state.app.name,
        state.app.pid,
        state.window.id,
        &state.window.title,
    );
    if let Err(e) = scope_check(rt, &engine, &state.app, &pin(&state.app), query) {
        return err(e);
    }
    if let Err(e) = page_check(rt, run, &engine, &app, &qp, query) {
        return err(e);
    }
    // Send only what changed when the agent already has this window's tree
    // and little changed (refs are stable, so its other indices still hold).
    let previous = rt.swap_view(&run.id, state.window.id, state.rows.clone());
    let body = match &previous {
        Some(prev) if !a.bool("full") => {
            tree_diff(prev, &state.rows).unwrap_or_else(|| state.tree.clone())
        }
        _ => state.tree.clone(),
    };
    let mut text = state.text_with(&body);
    // The app's other windows, so the agent can pick one by id without guessing.
    let others = engine.other_windows(&qp, state.window.id);
    if !others.is_empty() {
        let list: Vec<String> = others
            .iter()
            .take(6)
            .map(|(id, title)| format!("\"{title}\" (id {id})"))
            .collect();
        text.push_str(&format!(
            "\nOther windows of this app{}: {} (get_app_state with window=<id> switches to one)",
            if others.len() > 6 {
                format!(" ({} in all)", others.len())
            } else {
                String::new()
            },
            list.join(", ")
        ));
    }
    if let Some(pid) = state.app.pid {
        text.push_str(&web::tab_list(rt, run, pid, None, a.bool("full")));
    }
    // (Asked for and not there: the engine's own note says why.)
    if settings.advanced.efficient_mode
        && settings.advanced.screenshots_for_agents
        && !shots
        && state.screenshot.is_none()
    {
        text.push_str("\n(Efficient mode: no picture was sent. Pass screenshot=true when you need to see the window.)");
    }
    if settings.privacy.redact_secrets {
        text = anycu_policy::redact(&text);
    }
    text.push_str(&window_hand(rt, run, &app, query, &engine, &qp).note());
    // A read that found nothing changed in the same window reuses the last stored shot
    // (only one of this window, still on disk, with screenshots still kept).
    let reusable = reusable_shot(
        run.last_shot.as_deref(),
        run.window_id,
        state.window.id,
        settings.privacy.keep_screenshots,
        |f| rt.inner.journal.has_shot(f),
    );
    let unchanged = previous.as_ref().is_some_and(|p| p == &state.rows) && reusable.is_some();
    let shot_file = if unchanged {
        None
    } else {
        state
            .screenshot
            .as_ref()
            .filter(|_| settings.privacy.keep_screenshots)
            .and_then(|s| rt.inner.journal.save_shot(&s.jpeg))
    };
    if shot_file.is_some() {
        rt.inner
            .journal
            .enforce_cap(settings.privacy.max_screenshot_mb);
    }
    let logged_shot = shot_file.clone().or(reusable.filter(|_| unchanged));
    rt.update_run(&run.id, |r| {
        r.app = Some(state.app.name.clone());
        r.bundle_id = Some(state.app.bundle_id.clone());
        r.window_title = Some(state.window.title.clone());
        r.pid = state.app.pid;
        r.window_id = Some(state.window.id);
        r.last = format!("Looked at {}", state.app.name);
        // The last shot always shows the run's current window: a read that stores none
        // clears it.
        if !unchanged {
            r.last_shot = shot_file.clone();
        }
    });
    rt.log_ms(
        &run.id,
        &run.agent,
        &state.app.name,
        "get_app_state",
        &format!("Looked at {}", state.app.name),
        "ok",
        logged_shot,
        Some(started.elapsed().as_millis() as u64),
    );
    if let Some(pid) = state.app.pid {
        rt.emit(crate::Event::Target {
            run: run.id.clone(),
            agent: run.agent.clone(),
            pid,
            window_id: state.window.id,
            frame: state.window.frame,
            point: None,
            action: "get_app_state".into(),
            before: false,
            travel_ms: 0,
            gesture: String::new(),
        });
    }
    let mut content = vec![Content::text(text)];
    for shot in state.screenshot.iter().chain(state.popups.iter()) {
        content.push(Content::Image {
            data: base64::engine::general_purpose::STANDARD.encode(&shot.jpeg),
            mime_type: "image/jpeg".into(),
        });
    }
    (content, false)
}

/// The run's last stored screenshot, when an unchanged read of `window` may log it again:
/// it was taken of that window, screenshots are still kept, and the file is still there
/// (the size cap may have removed it).
fn reusable_shot(
    last: Option<&str>,
    last_window: Option<u32>,
    window: u32,
    keep: bool,
    exists: impl Fn(&str) -> bool,
) -> Option<String> {
    last.filter(|f| keep && last_window == Some(window) && exists(f))
        .map(str::to_string)
}

/// What becomes of the window an agent just opened when its task ends. `hook`: its host says
/// when its turn ends; `closes`: the window is closed then, whatever it shows.
fn end_note(hook: bool, closes: bool) -> &'static str {
    match (hook, closes) {
        (true, true) => {
            "\nThis window is closed for you when your turn ends: leave nothing in it that the user needs."
        }
        (true, false) => "",
        (false, true) => {
            "\nClose this window yourself when you are done with it (its close button): this host doesn't tell AnyCU when your turn ends, so it is closed for you only when your agent quits or the user stops you. Leave nothing in it that the user needs."
        }
        (false, false) => {
            "\nClose this window yourself when you are done with it (its close button): this host doesn't tell AnyCU when your turn ends, so it is closed for you only if it is still blank when your agent quits or the user stops you."
        }
    }
}

/// The browser for a page the agent named none for, and whether it is the user's default one:
/// `default` (what macOS opens web links with) when it is a browser that may be used here, the
/// running copy of it first. Else (a link router, say) the first such browser of `running`
/// (front first), else Safari.
fn pick_browser(
    default: Option<anycu_engine::AppInfo>,
    running: &[anycu_engine::AppInfo],
    safari: Option<anycu_engine::AppInfo>,
    usable: impl Fn(&anycu_engine::AppInfo) -> bool,
) -> Option<(anycu_engine::AppInfo, bool)> {
    if let Some(d) = default {
        let copies: Vec<_> = running
            .iter()
            .filter(|a| a.bundle_id.eq_ignore_ascii_case(&d.bundle_id) && usable(a))
            .collect();
        let copy = copies
            .iter()
            .find(|a| a.path == d.path)
            .or(copies.first())
            .map(|a| (*a).clone());
        if let Some(b) = copy.or(Some(d).filter(&usable)) {
            return Some((b, true));
        }
    }
    let other = running.iter().find(|a| usable(a)).cloned();
    other.or(safari.filter(usable)).map(|b| (b, false))
}

/// open_window: in the app the agent names, or with only a `url`, in the user's default browser.
fn open_window(rt: &Runtime, run: &RunInfo, a: &Args) -> Out {
    if a.req("app").is_ok() {
        return open_window_in(rt, run, a);
    }
    let Ok(url) = a.req("url") else {
        return err("Missing `app` (or `url`, for a web page in the user's default browser).");
    };
    let settings = rt.settings();
    let policy = Policy::for_program(&settings, &run.program);
    let scope = rt.scope();
    let running = anycu_engine::apps::running_front_first();
    let picked = pick_browser(
        anycu_engine::apps::default_for_web(),
        &running,
        rt.engine().find_app("com.apple.Safari").ok(),
        |b| {
            anycu_policy::is_browser(&b.bundle_id)
                && !policy.is_blocked(&b.bundle_id)
                && scope
                    .as_ref()
                    .is_none_or(|s| s.pids.is_empty() || b.pid.is_some_and(|p| s.pids.contains(&p)))
        },
    );
    let Some((browser, default)) = picked else {
        return err("There is no browser AnyCU can use here. Nothing was opened.");
    };
    // What the agent calls it from now on: its name, unless two running apps have that name.
    let twins = running.iter().filter(|r| r.name == browser.name).count() > 1;
    let name = match browser.pid {
        Some(p) if twins => format!("pid:{p}"),
        _ => browser.name.clone(),
    };
    let mut args = a.0.clone();
    args["app"] = Value::from(name.as_str());
    let (mut content, is_error) = open_window_in(rt, run, &Args(&args));
    if let Some(Content::Text { text }) = content.first_mut().filter(|_| !is_error) {
        *text = format!(
            "Opened {url} in {}{}. Use app=\"{name}\" for this page.\n{text}",
            browser.name,
            if default {
                ", the user's default browser"
            } else {
                " (what the user's Mac opens links with is no browser AnyCU can use here)"
            }
        );
    }
    (content, is_error)
}

/// A window of the agent's own, next to the user's (see Engine::open_window).
fn open_window_in(rt: &Runtime, run: &RunInfo, a: &Args) -> Out {
    let started = Instant::now();
    let query = match a.req("app") {
        Ok(q) => q,
        Err(e) => return err(e),
    };
    let mut app = match find_app_checked(rt, run, query) {
        Ok(app) => app,
        Err(e) => return err(e.to_string()),
    };
    if Policy::for_program(&rt.settings(), &run.program).is_blocked(&app.bundle_id) {
        return err(anycu_policy::not_found(query));
    }
    let path = a.str("path").filter(|p| !p.trim().is_empty());
    if let Some(s) = rt.scope() {
        if !s.pids.is_empty() && !app.pid.is_some_and(|p| s.pids.contains(&p)) {
            return err(anycu_policy::not_found(query));
        }
        // Compared after resolving `..` and links.
        let real = path
            .and_then(|p| std::fs::canonicalize(p).ok())
            .map(|p| p.to_string_lossy().into_owned());
        if path.is_some()
            && !s.roots.is_empty()
            && !real.as_deref().is_some_and(|p| {
                s.roots
                    .iter()
                    .any(|r| p == r || p.starts_with(&format!("{}/", r.trim_end_matches('/'))))
            })
        {
            return err("That folder is outside the folders this test session may use.");
        }
    }
    if let Err(e) = authorize(
        rt,
        run,
        &app.name,
        &app.bundle_id,
        "open_window",
        None,
        None,
        None,
        None,
    ) {
        return err(e);
    }
    if let Err(e) = rt.gate(&run.id) {
        return err(e);
    }
    if locked(rt) {
        return err(LOCKED);
    }
    // A website the agent hasn't been allowed on yet asks first.
    if let Some(url) = a.str("url")
        && let Err(e) = web::site_ok(rt, run, &app, url)
    {
        return err(e);
    }
    if let Err(e) = web::start(rt, run, a, &mut app) {
        return engine_err(rt, run, &app.name, "open_window", e, &pin(&app), query);
    }
    // (Starting it can take seconds.)
    if let Err(e) = web::ready(rt, run) {
        return err(e);
    }
    if let Some(out) = web::open(rt, run, a, &app) {
        return out;
    }
    let settings = rt.settings();
    let qp = pin(&app);
    let shots = settings
        .advanced
        .sends_screenshot(a.0.get("screenshot").and_then(Value::as_bool));
    let engine = rt.engine_for(&run.id);
    let opened = match engine.open_window(
        &qp,
        a.str("url"),
        path,
        shots,
        a.bool("additional"),
        settings.browsers.pages_in_tabs,
    ) {
        Ok(o) => o,
        Err(e) => {
            rt.set_meta(
                &run.id,
                "status",
                if matches!(e, EngineError::WindowChoice(_)) {
                    "uncertain"
                } else {
                    "withheld"
                },
            );
            return engine_err(rt, run, &app.name, "open_window", e, &qp, query);
        }
    };
    // The window is the task's from here on, whatever reading it gives below: recorded
    // before anything else can fail. Only a window this session created is its own to
    // close later; one that was already open (Finder showing the folder in an existing
    // window) never is.
    if opened.created && opened.window_id != 0 {
        rt.task_opened_window(
            &run.id,
            crate::OpenedWindow {
                pid: opened.pid,
                window_id: opened.window_id,
                app: opened.app.name.clone(),
                browser: anycu_policy::is_browser(&opened.app.bundle_id),
            },
        );
    }
    rt.update_run(&run.id, |r| {
        r.app = Some(opened.app.name.clone());
        r.bundle_id = Some(opened.app.bundle_id.clone());
        r.window_title = Some(opened.title.clone());
        r.pid = Some(opened.pid);
        if r.window_id != Some(opened.window_id) {
            r.last_shot = None;
        }
        r.window_id = Some(opened.window_id);
        r.last = format!("Opened a window in {}", opened.app.name);
    });
    rt.set_meta(
        &run.id,
        "status",
        if opened.reused {
            "already_satisfied"
        } else {
            "verified"
        },
    );
    rt.set_window_meta(
        &run.id,
        &opened.app.name,
        Some(opened.pid),
        opened.window_id,
        &opened.title,
    );
    let head = match (opened.created, opened.reused) {
        _ if opened.tab => format!(
            "Opened this in a new tab of the window you already have in {} (window id {}); no new window was opened. Your earlier pages are in its other tabs.",
            opened.app.name, opened.window_id
        ),
        (_, true) => format!(
            "This is your own window in {} (window id {}); nothing new was opened.",
            opened.app.name, opened.window_id
        ),
        (true, false) if opened.came_forward => format!(
            "Opened a window of your own (window id {}). Your actions in {} now go to it.",
            opened.window_id, opened.app.name
        ),
        (true, false) => format!(
            "Opened a window of your own (window id {}); the user's window kept the keyboard and stays on top. Your actions in {} now go to it.",
            opened.window_id, opened.app.name
        ),
        (false, false) => format!(
            "{} showed this in a window that was already open (window id {}), not a new one: it is not a window you opened, and it won't be closed for you. Your actions in {} now go to it.",
            opened.app.name, opened.window_id, opened.app.name
        ),
    };
    let mut text = head;
    for n in &opened.notes {
        text.push('\n');
        text.push_str(n);
    }
    if opened.created && !opened.reused {
        text.push_str(end_note(
            rt.run_has_hook(&run.id),
            settings.browsers.close_own_window_at_end
                && anycu_policy::is_browser(&opened.app.bundle_id),
        ));
    }
    rt.log_ms(
        &run.id,
        &run.agent,
        &opened.app.name,
        "open_window",
        &format!(
            "{} a window in {} (window id {})",
            if opened.reused { "Kept" } else { "Opened" },
            opened.app.name,
            opened.window_id
        ),
        "ok",
        None,
        Some(started.elapsed().as_millis() as u64),
    );
    let state = match opened.state {
        Ok(s) => s,
        Err(why) => {
            // The window exists and is the agent's: say so, and that a plain read is
            // what comes next (never another open_window).
            rt.forget_view(&run.id, opened.window_id);
            text.push_str(&format!(
                "\nIt couldn't be read yet ({}). The window is open: call get_app_state(\"{query}\") to read it; don't open another.",
                why.trim_end_matches('.')
            ));
            return ok(text.replace(&qp, query));
        }
    };
    if let Err(e) = scope_check(rt, &engine, &state.app, &pin(&state.app), query) {
        return err(e);
    }
    // Where the address led (a redirect, or the window's own page when none was given).
    if let Err(e) = page_check(rt, run, &engine, &app, &qp, query) {
        return err(format!(
            "The window is open (window id {}). {}",
            state.window.id,
            web::after_input(&e)
        ));
    }
    rt.swap_view(&run.id, state.window.id, state.rows.clone());
    text.push('\n');
    text.push_str(&state.text());
    if settings.privacy.redact_secrets {
        text = anycu_policy::redact(&text);
    }
    text.push_str(&window_hand(rt, run, &app, query, &engine, &qp).note());
    if let Some(pid) = state.app.pid {
        rt.emit(crate::Event::Target {
            run: run.id.clone(),
            agent: run.agent.clone(),
            pid,
            window_id: state.window.id,
            frame: state.window.frame,
            point: None,
            action: "open_window".into(),
            before: false,
            travel_ms: 0,
            gesture: String::new(),
        });
    }
    let mut content = vec![Content::text(text)];
    if let Some(shot) = &state.screenshot {
        content.push(Content::Image {
            data: base64::engine::general_purpose::STANDARD.encode(&shot.jpeg),
            mime_type: "image/jpeg".into(),
        });
    }
    (content, false)
}

/// A short summary when `new` is mostly the same as `old` (refs are stable,
/// so unchanged rows keep their indices); `None` means send the whole tree.
fn tree_diff(old: &[(String, String)], new: &[(String, String)]) -> Option<String> {
    if new.is_empty() {
        return None;
    }
    let (lines, n) = diff_rows(old, new)?;
    if n == 0 {
        return Some(
            "No change since your last get_app_state of this window: same elements, same indices. (full=true returns the whole tree.)\n"
                .into(),
        );
    }
    if n > 25 || n * 2 > new.len() {
        return None;
    }
    let mut s = format!(
        "Mostly the same as your last get_app_state of this window, and every unchanged element keeps its index. {}:\n",
        anycu_engine::counted(n, "changed row")
    );
    for l in lines {
        s.push_str(&l);
        s.push('\n');
    }
    Some(s)
}

/// The result of one action.
struct ActResult {
    text: String,
    is_error: bool,
    /// What is known about the action: `verified`, `changed`, `no_change`, `unconfirmed`
    /// (the app didn't answer in time), `withheld` (no input went out), `partial` (some
    /// input went out before it stopped) or `unverified` (sent, but the result the agent
    /// asked for didn't show), or `handed_over` (the user did a step in the window instead, so
    /// no input went out).
    status: &'static str,
    /// A menu or sheet the action opened, with its rows.
    surface: Option<Surface>,
    /// The window afterwards, and the app name as the agent wrote it.
    view: Option<(View, String)>,
    /// The check before input found another target than the one that was checked: no
    /// input went out, and the call may be checked again once.
    check_changed: bool,
    /// For an action on a text field: whether the keyboard focus is in it afterwards.
    focus_on_target: Option<bool>,
}

impl ActResult {
    /// Refused before any input went out.
    fn error(text: impl Into<String>) -> Self {
        ActResult {
            text: text.into(),
            is_error: true,
            status: "withheld",
            surface: None,
            view: None,
            check_changed: false,
            focus_on_target: None,
        }
    }

    /// Whether a batch step that acts wherever this one left things can't rely on it:
    /// nothing was seen to change, the app didn't confirm it, or it was aimed at a text
    /// field that doesn't have the keyboard focus afterwards.
    fn uncertain(&self) -> bool {
        matches!(self.status, "no_change" | "unconfirmed") || self.focus_on_target == Some(false)
    }

    /// The text an agent reads: what was done, then the menu or sheet it opened, then
    /// the rows of the window that changed.
    fn render(&self, rt: &Runtime, run: &RunInfo) -> String {
        let mut text = self.text.clone();
        let mut skip: &[u32] = &[];
        if let Some(s) = &self.surface {
            let mut t = s.text.trim_end().to_string();
            if rt.settings().privacy.redact_secrets {
                t = anycu_policy::redact(&t);
            }
            text = join(&text, &t);
            skip = &s.refs;
        }
        match &self.view {
            Some((v, query)) => join(&text, &view_text(rt, run, v, query, skip)),
            None => text,
        }
    }
}

fn status_name(s: Status) -> &'static str {
    match s {
        Status::Verified => "verified",
        Status::Changed => "changed",
        Status::NoChange => "no_change",
        Status::Unconfirmed => "unconfirmed",
    }
}

/// The lines of `cur` that `prev` didn't have, for two reads of a scrolling page: what
/// both start and end with is the page around the list, and the list's own rows overlap
/// where the end of the earlier read is the start of the later one. Repeated lines (a
/// speaker's name on every turn) are kept, since rows are matched by place, not by text.
fn new_lines(prev: &[String], cur: &[String]) -> Vec<String> {
    let head = prev.iter().zip(cur).take_while(|(a, b)| a == b).count();
    let (p, c) = (&prev[head..], &cur[head..]);
    let tail = p
        .iter()
        .rev()
        .zip(c.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (p, c) = (&p[..p.len() - tail], &c[..c.len() - tail]);
    let k = (0..=p.len().min(c.len()))
        .rev()
        .find(|k| p[p.len() - k..] == c[..*k])
        .unwrap_or(0);
    c[k..].to_vec()
}

/// `scroll` with collect=true: keeps scrolling to the end and returns every line of
/// text that came by, once, in one reply. For pages that only hold the rows on screen
/// (transcripts, chats, feeds), which otherwise take a scroll and a read for each step.
fn scroll_collect(
    rt: &Runtime,
    run: &RunInfo,
    app: &anycu_engine::AppInfo,
    engine: &Engine,
    q: &str,
    target: Option<Target>,
    direction: &str,
) -> Result<anycu_engine::Outcome, EngineError> {
    const MAX_CHARS: usize = 60_000;
    let started = Instant::now();
    // The place is fixed once: the row that was pointed at is replaced as the list moves.
    let at = engine.scroll_point(q, target)?;
    let mut view = engine.page_text(q)?;
    let mut all = view.clone();
    let (mut rounds, mut stalls, mut why) = (0, 0, "the end was reached");
    let mut last;
    loop {
        // Pause, Stop and the lock apply to every scroll, not only the first.
        rt.gate(&run.id).map_err(EngineError::NotActionable)?;
        if locked(rt) {
            return Err(EngineError::NotActionable(LOCKED.into()));
        }
        web::pages_still_ok(rt, run, app, engine, q)?;
        last = engine.scroll_from(q, None, at, direction, 0.8)?;
        rounds += 1;
        // New rows can take a moment to load.
        let deadline = Instant::now() + Duration::from_millis(1500);
        let mut now = engine.page_text(q)?;
        while now == view && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(120));
            now = engine.page_text(q)?;
        }
        if now == view {
            stalls += 1;
            if stalls >= 2 {
                break;
            }
            continue;
        }
        stalls = 0;
        all.extend(new_lines(&view, &now));
        view = now;
        if all.iter().map(|l| l.len() + 1).sum::<usize>() > MAX_CHARS {
            why = "the size limit was reached; scroll with collect again from here for the rest";
            break;
        }
        if rounds >= 200 || started.elapsed() > Duration::from_secs(90) {
            why = "the time limit was reached; scroll with collect again from here for the rest";
            break;
        }
    }
    let mut text = all.join("\n");
    // Before the cut: half a secret wouldn't be known as one.
    if rt.settings().privacy.redact_secrets {
        text = anycu_policy::redact(&text);
    }
    if text.len() > MAX_CHARS {
        let mut cut = MAX_CHARS;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    last.text = format!(
        "Scrolled {direction} {} and stopped because {why}. {} of text, in order, each once:\n{text}",
        anycu_engine::counted(rounds, "time"),
        anycu_engine::counted(all.len(), "line")
    );
    last.after = None;
    last.surface = None;
    Ok(last)
}

/// How the agent's cursor shows this input (the app animates it): a click's kind, or a
/// scroll's direction; empty for a plain click and everything else.
fn gesture(tool: &str, a: &Args) -> String {
    match tool {
        "click" => match hold(a) {
            Some(d) => format!("hold:{}", d.as_millis()),
            None if a.str("button") == Some("right") => "right".into(),
            None if a.u32("click_count").unwrap_or(1) >= 2 => "double".into(),
            None => String::new(),
        },
        "scroll" => a.str("direction").unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

/// How long a click or key is held (`duration`, seconds, at most 5); `None` for a
/// normal press.
fn hold(a: &Args) -> Option<Duration> {
    a.f64("duration")
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| Duration::from_secs_f64(d.min(5.0)))
}

/// The agent's window in `app`, as something to hand to the user.
fn window_hand<'a>(
    rt: &'a Runtime,
    run: &'a RunInfo,
    app: &'a anycu_engine::AppInfo,
    query: &'a str,
    engine: &'a Engine,
    qp: &'a str,
) -> Hand<'a> {
    Hand {
        rt,
        run,
        app,
        query,
        route: Route::Window { engine, qp },
    }
}

/// Whether this action can be a step the user does instead: a plain click or press, a key, or
/// text going into a field.
fn can_hand_over(tool: &str, a: &Args) -> bool {
    match tool {
        "click" => {
            a.str("button").unwrap_or("left") == "left"
                && a.str("menu").is_none_or(|m| m.trim().is_empty())
        }
        "perform_secondary_action" => matches!(
            normalize_action(a.str("action").unwrap_or_default()).as_str(),
            "AXPress" | "AXConfirm" | "AXPick"
        ),
        "type_text" | "paste" | "set_value" | "press_key" => true,
        _ => false,
    }
}

/// What was judged at a pixel (`Approved`); an element is known by its index instead.
fn at_pixel(target: Option<Target>, judged: Option<&TargetInfo>) -> Option<(String, String)> {
    judged
        .filter(|_| matches!(target, Some(Target::Point { .. })))
        .map(|i| (i.role.clone(), i.label.clone()))
}

/// What a drag inside `t` is judged as on top of its two ends: a click on `t`, when a click there
/// does something and `t` has a name to judge it by (one without asks as its ends always did).
fn inside_control(t: Option<TargetInfo>) -> Option<TargetInfo> {
    t.filter(|t| anycu_policy::is_control(&t.role) && !t.label.trim().is_empty())
}

/// The tool and the key an action is judged by. `on_button`: its key presses a button of a system
/// panel (`Engine::key_button`), so it is a click on that button and no key.
fn judged_as<'a>(
    tool: &'a str,
    key: Option<&'a str>,
    on_button: bool,
) -> (&'a str, Option<&'a str>) {
    if on_button {
        ("click", None)
    } else {
        (tool, key)
    }
}

/// Whether this action could submit a sign-in form in a window read through Accessibility
/// (`anycu_policy::may_submit_sign_in`). In a browser only on the page: Return in the address
/// bar goes to another one.
fn may_submit(
    tool: &str,
    a: &Args,
    key: Option<&str>,
    target: Option<&TargetInfo>,
    bundle: &str,
) -> bool {
    let key = match tool {
        // Its line breaks press Return.
        "type_text" if a.str("text").is_some_and(|t| t.contains(['\n', '\r'])) => Some("Return"),
        "type_text" | "paste" | "set_value" => return false,
        _ => key,
    };
    can_hand_over(tool, a)
        && (tool != "press_key" || key.is_some())
        && target.is_some_and(|t| {
            (t.in_web || !anycu_policy::is_browser(bundle))
                && anycu_policy::may_submit_sign_in(&t.role, &t.label, t.secure, key)
        })
}

/// Whether an action presses Return: the key, or a line break in typed text.
fn presses_return(tool: &str, key: Option<&str>, text: Option<&str>) -> bool {
    key.is_some_and(anycu_policy::is_return_key)
        || tool == "type_text"
            && text.is_some_and(|t| t.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
}

const PAYS_ANEW: &str = "The page changed while this was checked: Return may now press another button that pays. Nothing was sent; look again.";

/// Whether Return would now press a button that pays, other than the one the user was asked about.
fn pays_anew(asked: Option<&str>, now: Option<&str>) -> bool {
    now.is_some() && now != asked
}

/// What Return may press, of a page's buttons that pay (`None`: they couldn't be read), as
/// `Check::pays` names it: all of them, so that one more is seen (`pays_anew`).
fn paying(buttons: Option<Vec<String>>) -> Option<String> {
    let Some(mut b) = buttons else {
        return Some(String::new());
    };
    b.sort();
    b.dedup();
    (!b.is_empty()).then(|| b.join(" / "))
}

fn judge_terminal(bundle: &str, t: &anycu_engine::Terminal) -> Terminal {
    anycu_policy::terminal(bundle, t.known, t.name.as_deref())
}

fn act(rt: &Runtime, run: &RunInfo, tool: &str, a: &Args) -> ActResult {
    let mut r = act_once(rt, run, tool, a);
    if r.check_changed {
        // What the keys or the click would hit changed between the check and the input (a
        // menu still closing, focus moving back): nothing went out, so the new target is
        // checked like the first one (policy and approval included) and the call goes on,
        // once. A second change is the agent's to look at.
        let fresh = rt.run_info(&run.id).unwrap_or_else(|| run.clone());
        r = act_once(rt, &fresh, tool, a);
    }
    // Both routes, refusals and collected text included.
    if rt.settings().privacy.redact_secrets {
        r.text = anycu_policy::redact(&r.text);
    }
    r
}

fn act_once(rt: &Runtime, run: &RunInfo, tool: &str, a: &Args) -> ActResult {
    let started = Instant::now();
    let query = match a.req("app") {
        Ok(q) => q,
        Err(e) => return ActResult::error(e),
    };
    let app = match find_app_checked(rt, run, query) {
        Ok(app) => app,
        Err(e) => return ActResult::error(e.to_string()),
    };
    // Hidden refusal for blocked apps before anything else.
    if Policy::for_program(&rt.settings(), &run.program).is_blocked(&app.bundle_id) {
        return ActResult::error(anycu_policy::not_found(query));
    }
    // This session's own workspace in the app: its window, its refs, its last read.
    let engine = rt.engine_for(&run.id);
    let engine = &engine;
    let qp = pin(&app);
    if let Err(e) = scope_check(rt, engine, &app, &qp, query) {
        return ActResult::error(e);
    }
    match web::tab(rt, run, &app, a) {
        Ok(Some(_)) if hold(a).is_some() => {
            return ActResult::error(
                "A held click or key (duration) isn't done yet in a browser tab used through AnyCU's extension. Nothing was done.",
            );
        }
        Ok(Some(t)) => return web::act(rt, run, tool, a, &app, t, query),
        Ok(None) if !a.strings("files").is_empty() => {
            return ActResult::error(
                "`files` works only in a browser tab used through AnyCU's extension. Nothing was done.",
            );
        }
        Ok(None) => {}
        Err(e) => return ActResult::error(e),
    }
    let fail = |e: EngineError| {
        let withheld = e.withheld();
        let check_changed = matches!(e, EngineError::CheckChanged(_));
        if matches!(e, EngineError::TargetClosed(_)) {
            // The preview and the menu bar show the truth: this agent has no window now.
            rt.update_run(&run.id, |r| {
                r.window_id = None;
                r.last_shot = None;
                r.last = "Stopped: its window closed".into();
            });
        }
        let (c, _) = engine_err(rt, run, &app.name, tool, e, &qp, query);
        ActResult {
            status: if withheld { "withheld" } else { "partial" },
            check_changed,
            ..ActResult::error(match &c[0] {
                Content::Text { text } => text.clone(),
                _ => String::new(),
            })
        }
    };

    // A page the agent may not use takes no input either (the user may have gone there).
    match web::page_urls(rt, &app, engine, &qp, false) {
        Err(e) => return fail(e),
        Ok(urls) => {
            if let Err(e) = web::pages_ok(rt, run, &app, &urls) {
                return ActResult::error(e);
            }
        }
    }

    // What the action will touch (for the policy).
    let target = match tool {
        "click" | "scroll" => match a.target("") {
            Ok(t) => t,
            Err(e) => return ActResult::error(e),
        },
        "drag" => match a.target("from_") {
            Ok(t) => t,
            Err(e) => return ActResult::error(e),
        },
        "set_value" | "select_text" | "perform_secondary_action" | "select" => {
            // select: the list can be given by any of its rows.
            let first_ref = (tool == "select")
                .then(|| a.u32s("element_indices").first().copied())
                .flatten();
            match a.u32("element_index").or(first_ref) {
                Some(i) => Some(Target::Element(i)),
                None => return ActResult::error("Missing `element_index`."),
            }
        }
        "type_text" | "paste" => a.u32("element_index").map(Target::Element),
        _ => None,
    };
    // click(menu="Edit > Transformations > Make Upper Case"): a menu bar command.
    let menu: Option<Vec<String>> = (tool == "click")
        .then(|| a.str("menu"))
        .flatten()
        .filter(|m| !m.trim().is_empty())
        .map(menu_path);
    if tool == "click" && target.is_none() && menu.is_none() {
        return ActResult::error("Give `element_index`, `x` and `y`, or `menu`.");
    }
    if tool == "drag" && target.is_none() {
        return ActResult::error("Give `from_element_index`, or `from_x` and `from_y`.");
    }
    // A key that presses a button of an Open or Save panel is judged as a click on that button.
    let button = match (tool, a.str("key")) {
        ("press_key", Some(k)) => match engine.key_button(&qp, k) {
            Ok(b) => b,
            Err(e) => return fail(e),
        },
        _ => None,
    };
    let on_button = button.is_some();
    let info = match (&menu, target) {
        _ if on_button => button,
        (Some(path), _) => match engine.menu_info(&qp, path) {
            Ok(i) => Some(i),
            Err(e) => return fail(e),
        },
        (None, Some(t)) => match engine.target_info(&qp, t) {
            Ok(i) => Some(i),
            Err(e) => return fail(e),
        },
        (None, None) if matches!(tool, "type_text" | "paste" | "press_key") => {
            match engine.focused_info(&qp) {
                Ok(i) => i,
                Err(e) => return fail(e),
            }
        }
        (None, None) => None,
    };
    // A drag also touches its end point.
    let to_target = if tool == "drag" {
        match a.target("to_") {
            Ok(Some(t)) => Some(t),
            Ok(None) => {
                return ActResult::error("Give `to_element_index`, or `to_x` and `to_y`.");
            }
            Err(e) => return ActResult::error(e),
        }
    } else {
        None
    };
    if let (Some(from), Some(to)) = (target, to_target) {
        match engine.drag_is_click(&qp, from, to) {
            Ok(false) => {}
            Ok(true) => return ActResult::error(anycu_engine::DRAG_IS_CLICK),
            Err(e) => return fail(e),
        }
    }
    // (An end that can't be told is not judged, so nothing goes there.)
    let to_info = match to_target.map(|t| engine.target_info(&qp, t)).transpose() {
        Ok(i) => i,
        Err(e) => return fail(e),
    };
    // Both ends in one control: the page may take it as a click, so it is judged as one too.
    let inside = match (target, to_target) {
        (Some(from), Some(to)) => match engine.drag_inside(&qp, from, to) {
            Ok(t) => inside_control(t),
            Err(e) => return fail(e),
        },
        _ => None,
    };
    let raw_text = if tool == "set_value" {
        a.str("value")
    } else {
        a.str("text")
    };
    // A formatted paste is checked as the text it inserts: HTML or Markdown blocks become
    // line breaks that the raw text may not contain (a messaging app could send on them).
    let format = if tool == "paste" {
        match paste_format(a) {
            Ok(f) => f,
            Err(e) => return ActResult::error(e),
        }
    } else {
        anycu_engine::PasteFormat::Text
    };
    // A line break in either form counts: the raw text's is kept for the check.
    let inserted = raw_text.map(|t| {
        let plain = match format {
            anycu_engine::PasteFormat::Text => return t.to_string(),
            anycu_engine::PasteFormat::Markdown => anycu_engine::markdown::to_plain(t),
            anycu_engine::PasteFormat::Html => anycu_engine::markdown::html_policy_text(t),
        };
        if t.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
            format!("{plain}\n{t}")
        } else {
            plain
        }
    });
    let text = inserted.as_deref();
    if raw_text.is_some_and(bad_control_chars) || text.is_some_and(bad_control_chars) {
        return ActResult::error(
            "The text contains control characters. Send plain text; use press_key for keys.",
        );
    }
    let flags = match anycu_engine::modifier_flags(&a.strings("modifiers")) {
        Ok(f) => f,
        Err(e) => return ActResult::error(e),
    };
    // perform_secondary_action: only known actions; Confirm counts as Return.
    let (mut policy_tool, mut key) = judged_as(tool, a.str("key"), on_button);
    if tool == "perform_secondary_action" {
        let action = normalize_action(a.str("action").unwrap_or_default());
        if !SECONDARY_ACTIONS.contains(&action.as_str()) {
            return ActResult::error(format!(
                "Unsupported action {action}. Use one of: {}.",
                SECONDARY_ACTIONS.join(", ")
            ));
        }
        if action == "AXConfirm" {
            policy_tool = "confirm";
            key = Some("Return");
        }
    }
    // What it would do to files (Finder): from the menu item, the key, or the drop.
    let effect = match tool {
        "press_key" => key.and_then(|k| engine.key_effect(&qp, k)),
        "drag" => match (target, to_target) {
            (Some(f), Some(t)) => engine.drag_effect(&qp, f, t),
            _ => None,
        },
        _ => info.as_ref().and_then(|i| i.effect.clone()),
    };
    let agent_clip =
        || engine.clipboard_is_agents() && rt.clip_owner().as_deref() == Some(run.id.as_str());
    // Read before and after the check: if either saw the agent's own copy, the
    // engine checks it is still there right before a paste goes out.
    let clip_before = agent_clip();
    // For typed text in a browser: the card says where it goes. The engine has no verified
    // address for the window here, and its title is the page's own (a page can title itself
    // "paypal.com"), so it is named as such.
    let dest = engine.bound_window(&qp).map(|w| {
        format!(
            "{}, the page titled \"{}\" (the title is the page's own words, not a verified site)",
            app.name, w.2
        )
    });
    let hand = window_hand(rt, run, &app, query, engine, &qp);
    let (judged, as_tool) = match &inside {
        Some(t) => {
            policy_tool = "drag_inside";
            (Some(t), "click")
        }
        None if on_button => (info.as_ref(), policy_tool),
        None => (info.as_ref(), tool),
    };
    let submits = may_submit(as_tool, a, key, judged, &app.bundle_id);
    // Also for text into a password field: the hand-off then watches that field.
    let submits = rt.settings().approvals.hands_off_sign_ins()
        && (submits || info.as_ref().is_some_and(|i| i.secure))
        && match engine.password_near(&qp, target) {
            Ok(shown) => submits && may_be_sign_in(shown),
            Err(e @ EngineError::TargetClosed(_)) => return fail(e),
            Err(_) => submits,
        };
    // Return in a field can press a button of the page that pays, without touching it.
    let what_pays = || -> Result<Option<String>, EngineError> {
        if rt.settings().approvals.asks_before_paying()
            && menu.is_none()
            && presses_return(tool, key, raw_text)
            && let Some(i) = info.as_ref().filter(|i| i.in_web)
            && anycu_policy::may_submit_form(&i.role, None, "")
        {
            let buttons = engine.form_buttons(
                &qp,
                target,
                |n| {
                    // (Not `label`, which falls back to what the field holds: the agent's own words.)
                    let names = [&n.title, &n.description, &n.placeholder];
                    let name = names.map(|n| n.as_deref().unwrap_or_default()).join(" ");
                    anycu_policy::may_submit_form(&n.role, n.subrole.as_deref(), &name)
                },
                anycu_policy::is_payment,
                anycu_policy::is_sign_up,
            )?;
            return Ok(paying(buttons));
        }
        Ok(None)
    };
    let pays = match what_pays() {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    // Whether what it types goes into a terminal. A menu's Paste goes where the keyboard focus is.
    let pastes = info
        .as_ref()
        .is_some_and(|i| i.paste || anycu_policy::is_paste_menu_item(&i.role, &i.label));
    let ask_for_terminals = rt.settings().approvals.asks_before_terminals();
    let mut terminal = Terminal::No;
    // The one it was, and the one a pop-up's Paste option goes into: each has its own answer.
    let (mut into, mut paste_into) = (None, None);
    if ask_for_terminals && (pastes || need_of(policy_tool).0 == Need::Type) {
        match engine.terminal(&qp, target.filter(|_| !pastes)) {
            Ok(t) => {
                terminal = judge_terminal(&app.bundle_id, &t);
                into = (terminal != Terminal::No).then_some(t);
            }
            Err(e) => return fail(e),
        }
    }
    match authorize_to(
        rt,
        run,
        &app.name,
        &app.bundle_id,
        policy_tool,
        judged,
        text,
        key,
        effect.as_ref(),
        dest.as_deref(),
        Some((&hand, can_hand_over(as_tool, a).then_some(submits))),
        pays.as_deref().map(|name| Pays {
            name,
            presses: false,
        }),
        terminal,
    ) {
        Ok(()) => {}
        Err(Stop::No(e)) => return ActResult::error(e),
        Err(Stop::Done(how)) => {
            return hand.result(format!("{how} Your own action ({tool}) was not sent."));
        }
    }
    // Choosing an option in a pop-up menu presses that option: check it too
    // (a menu button's "Share…" or "Delete from Library").
    if matches!(tool, "select" | "set_value")
        && let Some(i) = &info
        && matches!(
            i.role.as_str(),
            "AXPopUpButton" | "AXMenuButton" | "AXComboBox"
        )
    {
        let options: Vec<String> = if tool == "select" {
            a.strings("items")
        } else {
            a.str("value")
                .map(|v| vec![v.to_string()])
                .unwrap_or_default()
        };
        for o in options {
            let item = TargetInfo {
                role: "AXMenuItem".into(),
                // An option titled Paste… is known by its label here; one known
                // only by its ⌘V key equivalent (a localized title) is refused
                // by the engine unless the clipboard holds this run's copy.
                paste: anycu_policy::is_paste_menu_item("AXMenuItem", &o),
                label: o,
                ..i.clone()
            };
            // (Paste goes where the keyboard focus is, not into the pop-up.)
            let mut terminal = Terminal::No;
            if ask_for_terminals && item.paste {
                match engine.terminal(&qp, None) {
                    Ok(t) => {
                        terminal = judge_terminal(&app.bundle_id, &t);
                        paste_into = (terminal != Terminal::No).then_some(t);
                    }
                    Err(e) => return fail(e),
                }
            }
            if let Err(e) = authorize_to(
                rt,
                run,
                &app.name,
                &app.bundle_id,
                "click",
                Some(&item),
                None,
                None,
                None,
                None,
                None,
                None,
                terminal,
            ) {
                return ActResult::error(e.text());
            }
        }
    }
    let terminal_check = |allowed| {
        ask_for_terminals.then_some(TerminalCheck {
            rule: |app, t| judge_terminal(app, t) != Terminal::No,
            allowed,
        })
    };
    // What was checked; the engine checks it again right before input.
    let approved = Approved {
        effect: effect.clone(),
        target: at_pixel(target, info.as_ref()),
        end: at_pixel(to_target, to_info.as_ref()),
        agent_clipboard: clip_before || agent_clip(),
        // Keys or text with no named element: where they were checked to go
        // (checked again right before they go out).
        focus: (menu.is_none()
            && target.is_none()
            && !on_button
            && matches!(tool, "type_text" | "paste" | "press_key"))
        .then(|| info.as_ref().map(|i| (i.role.clone(), i.label.clone()))),
        button: (tool == "press_key").then(|| {
            info.as_ref()
                .filter(|_| on_button)
                .map(|i| (i.role.clone(), i.label.clone()))
        }),
        terminal: terminal_check(into),
        paste_terminal: terminal_check(paste_into),
    };
    // The ends of a drag, but not one that is what was just judged under its name.
    let ends = inside
        .as_ref()
        .and(info.as_ref())
        .into_iter()
        .chain(&to_info);
    for t in ends.filter(|t| {
        inside.as_ref().is_none_or(|i| {
            (&i.role, &i.label) != (&t.role, &t.label)
                || !anycu_policy::is_identified(&t.role, &t.label)
        })
    }) {
        if let Err(e) = authorize(
            rt,
            run,
            &app.name,
            &app.bundle_id,
            tool,
            Some(t),
            None,
            None,
            None,
        ) {
            return ActResult::error(e);
        }
    }

    if let Some(key) = engine.target_window(&qp)
        && let Err(e) = rt.lease(&run.id, key)
    {
        return ActResult::error(e);
    }
    // The agent's cursor sets off for the point first and the input waits until it is there,
    // so the user sees where the agent acts before it does (only with the cursor drawn).
    let point = target.and_then(|t| engine.point_of(&qp, t));
    if let (Some(p), Some((pid, wid)), Some(frame)) =
        (point, engine.target_window(&qp), engine.window_rect(&qp))
    {
        let travel_ms = rt.cursor_travel(&run.id, wid, [p.x, p.y]);
        rt.emit(crate::Event::Target {
            run: run.id.clone(),
            agent: run.agent.clone(),
            pid,
            window_id: wid,
            frame,
            point: Some([p.x, p.y]),
            action: tool.to_string(),
            before: true,
            travel_ms,
            gesture: gesture(tool, a),
        });
        std::thread::sleep(Duration::from_millis(travel_ms as u64));
    }
    // Last checks right before input is sent: an approval, a wait for another agent's
    // window or the cursor's travel may have taken a while, and the user may have paused,
    // stopped or locked the Mac meanwhile.
    if let Err(e) = rt.gate(&run.id) {
        return ActResult::error(e);
    }
    if locked(rt) {
        return ActResult::error(LOCKED);
    }
    if let Err(e) = web::pages_still_ok(rt, run, &app, engine, &qp) {
        return fail(e);
    }
    // (Checked again from the start, once: `act`.)
    match what_pays() {
        Ok(now) if pays_anew(pays.as_deref(), now.as_deref()) => {
            return fail(EngineError::CheckChanged(PAYS_ANEW.into()));
        }
        Ok(_) => {}
        Err(e) => return fail(e),
    }
    // Counts the cursor's travel as queue time (before the engine is called).
    let queue_ms = started.elapsed().as_millis() as u64;

    let q = qp.as_str();
    let expect = a.expect();
    let result: Result<Outcome, EngineError> = match tool {
        "click" if menu.is_some() && hold(a).is_some() => {
            return ActResult::error(
                "A menu bar command can't be held (duration). Nothing was done.",
            );
        }
        "click" if menu.is_some() => {
            engine.click_menu(q, menu.as_deref().unwrap_or_default(), &approved)
        }
        "click" => {
            let button = match a.str("button").unwrap_or("left") {
                "right" => MouseButton::Right,
                "middle" => MouseButton::Middle,
                _ => MouseButton::Left,
            };
            let count = a.u32("click_count").unwrap_or(1).clamp(1, 3) as u8;
            engine.click(
                q,
                target.expect("checked"),
                button,
                count,
                flags,
                hold(a).unwrap_or_default(),
                expect,
                &approved,
            )
        }
        "set_value" => match a.str("value") {
            Some(v) => {
                engine.set_value(q, a.u32("element_index").unwrap_or(0), v, expect, &approved)
            }
            None => return ActResult::error("Missing `value`."),
        },
        "type_text" => match a.str("text") {
            Some(t) => engine.type_text(q, t, a.u32("element_index"), expect, &approved),
            None => return ActResult::error("Missing `text`."),
        },
        "paste" => match a.str("text") {
            Some(t) => engine.paste(q, t, a.u32("element_index"), expect, format, &approved),
            None => return ActResult::error("Missing `text`."),
        },
        "press_key" => match a.str("key") {
            Some(k) => engine.press_key(q, k, hold(a).unwrap_or_default(), &approved),
            None => return ActResult::error("Missing `key`."),
        },
        "scroll" => match a.str("direction") {
            Some(d) if a.bool("collect") => scroll_collect(rt, run, &app, engine, q, target, d),
            Some(d) => engine.scroll(q, target, d, a.f64("pages").unwrap_or(1.0)),
            None => return ActResult::error("Missing `direction`."),
        },
        "drag" => engine.drag(
            q,
            target.expect("checked"),
            to_target.expect("checked"),
            flags,
            &approved,
        ),
        "select_text" => {
            let kind = match a.str("selection_type").unwrap_or("text") {
                "text" => anycu_engine::SelectionType::Text,
                "cursor_before" => anycu_engine::SelectionType::CursorBefore,
                "cursor_after" => anycu_engine::SelectionType::CursorAfter,
                other => {
                    return ActResult::error(format!(
                        "Unknown selection_type \"{other}\": use text, cursor_before or cursor_after. Nothing was done."
                    ));
                }
            };
            engine.select_text(
                q,
                a.u32("element_index").unwrap_or(0),
                a.str("text").unwrap_or(""),
                a.str("prefix").unwrap_or(""),
                a.str("suffix").unwrap_or(""),
                kind,
            )
        }
        "perform_secondary_action" => match a.str("action") {
            Some(act) => engine.perform_action(
                q,
                a.u32("element_index").unwrap_or(0),
                act,
                expect,
                &approved,
            ),
            None => return ActResult::error("Missing `action`."),
        },
        "select" => {
            let mode = match a.str("mode").unwrap_or("replace") {
                "add" => SelectMode::Add,
                "remove" => SelectMode::Remove,
                _ => SelectMode::Replace,
            };
            let names = a.strings("items");
            let refs = a.u32s("element_indices");
            if names.is_empty() && refs.is_empty() {
                return ActResult::error("Pass items (names) or element_indices to select.");
            }
            let list = a
                .u32("element_index")
                .or(refs.first().copied())
                .unwrap_or(0);
            engine.select(q, list, &names, &refs, mode, &approved)
        }
        _ => unreachable!(),
    };
    let ms = started.elapsed().as_millis() as u64;
    let outcome = match result {
        Ok(o) => o,
        Err(e) => return fail(e),
    };
    let summary = outcome.text.replace(&qp, query);
    if outcome.copied {
        rt.set_clip_owner(Some(run.id.clone()));
    }
    // The user pressed keys while the agent's window held their focus:
    // the action happened, but its result is an error (the agent must
    // check its window), and Activity records the count.
    let interfered = outcome.interfered > 0;
    let mut status = status_name(outcome.status);
    // Where the action really ran: the run, the preview and an approval card that
    // follows all show that window.
    let bound = engine.bound_window(q);
    rt.update_run(&run.id, |r| {
        r.actions += 1;
        r.last = anycu_engine::cut(&summary, 200);
        if let Some((pid, wid, title)) = &bound {
            if r.window_id != Some(*wid) {
                r.last_shot = None;
            }
            r.pid = Some(*pid);
            r.window_id = Some(*wid);
            r.window_title = Some(title.clone());
            r.app = Some(app.name.clone());
            r.bundle_id = Some(app.bundle_id.clone());
        }
    });
    if let Some((pid, wid, title)) = &bound {
        rt.set_window_meta(&run.id, &app.name, Some(*pid), *wid, title);
    }
    rt.log_entry(Entry {
        ts: crate::journal::now(),
        run: run.id.clone(),
        agent: run.agent.clone(),
        app: app.name.clone(),
        tool: tool.to_string(),
        summary: summary.clone(),
        decision: if interfered { "failed" } else { "ok" }.to_string(),
        shot: None,
        ms: Some(ms),
        status: Some(status.to_string()),
        queue_ms: Some(queue_ms),
        input_ms: Some(queue_ms + outcome.input_ms),
        effect_ms: outcome.effect_ms.map(|e| queue_ms + e),
        window: outcome.window.map(|w| w.1),
        ..Entry::default()
    });
    rt.set_timing(
        &run.id,
        queue_ms,
        queue_ms + outcome.input_ms,
        outcome.effect_ms.map(|e| queue_ms + e),
    );
    if let (Some((pid, wid)), Some(frame)) = (engine.target_window(q), engine.window_rect(q)) {
        rt.emit(crate::Event::Target {
            run: run.id.clone(),
            agent: run.agent.clone(),
            pid,
            window_id: wid,
            frame,
            point: point.map(|p| [p.x, p.y]),
            action: tool.to_string(),
            before: false,
            travel_ms: 0,
            gesture: gesture(tool, a),
        });
    }
    // In a test scope, a window that left the allowed folders is not shown.
    let mut view = outcome.after.map(|v| (v, query.to_string()));
    if let Err(e) = scope_check(rt, engine, &app, &qp, query) {
        return ActResult {
            text: format!("{summary}\n{e}"),
            is_error: interfered,
            status,
            surface: None,
            view: None,
            check_changed: false,
            focus_on_target: outcome.focus_on_target,
        };
    }
    let mut text = summary;
    let redact = rt.settings().privacy.redact_secrets;
    if redact {
        text = anycu_policy::redact(&text);
    }
    let redact_view = |v: &mut View| {
        if redact {
            v.tree = anycu_policy::redact(&v.tree);
            for r in v.rows.iter_mut() {
                r.1 = anycu_policy::redact(&r.1);
            }
        }
    };
    if let Some((v, _)) = view.as_mut() {
        redact_view(v);
    }
    let mut is_error = interfered;
    // The result the agent said should follow (a dialog, a page, a label), waited for
    // here so it needs no polling, and never taken for granted: this is separate from
    // `expect`, which is about the target before the action.
    let want = a.str("expect_after").filter(|t| !t.trim().is_empty());
    let want_gone = a.str("expect_gone").filter(|t| !t.trim().is_empty());
    if !interfered && (want.is_some() || want_gone.is_some()) {
        let timeout = a.f64("timeout").unwrap_or(3.0).clamp(0.2, 15.0);
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        let mut pending: Vec<(&str, bool)> = Vec::new();
        pending.extend(want.map(|t| (t, false)));
        pending.extend(want_gone.map(|t| (t, true)));
        let mut seen: Vec<String> = Vec::new();
        let mut last = None;
        let mut failed: Option<String> = None;
        'wait: loop {
            if let Err(e) = rt.gate(&run.id) {
                failed = Some(e);
                break;
            }
            let mut left = Vec::new();
            for (t, gone) in pending.drain(..) {
                match engine.wait_check(q, Some(t), None, gone, &mut last) {
                    Ok(Some(mut o)) => {
                        seen.push(if gone {
                            format!("\"{t}\" is gone")
                        } else {
                            // Cut here: inside a sentence no row is looked for.
                            let mut found = o.text.replace("Found: ", "");
                            if redact {
                                found = anycu_policy::redact(&found);
                            }
                            brief::rows(&found, Some(t)).0
                        });
                        if let Some(mut v) = o.after.take() {
                            redact_view(&mut v);
                            view = Some((v, query.to_string()));
                        }
                    }
                    Ok(None) => left.push((t, gone)),
                    Err(e) => {
                        failed = Some(e.to_string().replace(&qp, query));
                        break 'wait;
                    }
                }
            }
            pending = left;
            if pending.is_empty() || Instant::now() > deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(120));
        }
        if let Some(why) = failed {
            // The reason is a refusal's text, and its "Nothing was done." isn't true here: this action's input went out
            // (an agent that closed its own window with expect_gone read both in one result).
            let why = why.replace(" Nothing was done.", "");
            text.push_str(&format!(
                " The action's input was sent, but the result you expected couldn't be checked: {why}"
            ));
            status = "unverified";
            is_error = true;
        } else if pending.is_empty() {
            let mut seen = seen.join("; ");
            if redact {
                seen = anycu_policy::redact(&seen);
            }
            text.push_str(&format!(" Expected result seen: {seen}."));
            status = "verified";
        } else {
            let missing: Vec<String> = pending
                .iter()
                .map(|(t, gone)| {
                    if *gone {
                        format!("\"{t}\" is still there")
                    } else {
                        format!("\"{t}\" didn't show")
                    }
                })
                .collect();
            text.push_str(&format!(
                " The action's input was sent, but the result you expected was not seen within {timeout:.1} s: {}. Don't repeat the action blindly: look at the rows below (or get_app_state) first.",
                missing.join("; ")
            ));
            status = "unverified";
            is_error = true;
        }
    }
    // Where the action led: nothing of a page the agent may not use goes back, not even
    // what the action was seen to change.
    if let Err(e) = page_check(rt, run, engine, &app, &qp, query) {
        return ActResult {
            text: format!("{tool}: the input was sent. {}", web::after_input(&e)),
            is_error: true,
            status,
            surface: None,
            view: None,
            check_changed: false,
            focus_on_target: outcome.focus_on_target,
        };
    }
    if view.is_some() {
        text.push_str(&hand.note());
    }
    ActResult {
        text,
        is_error,
        status,
        surface: outcome.surface,
        view,
        check_changed: false,
        focus_on_target: outcome.focus_on_target,
    }
}

fn find(rt: &Runtime, run: &RunInfo, a: &Args) -> Out {
    let started = Instant::now();
    let query = match a.req("app") {
        Ok(q) => q,
        Err(e) => return err(e),
    };
    let app = match find_app_checked(rt, run, query) {
        Ok(app) => app,
        Err(e) => return err(e.to_string()),
    };
    if Policy::for_program(&rt.settings(), &run.program).is_blocked(&app.bundle_id) {
        return err(anycu_policy::not_found(query));
    }
    let qp = pin(&app);
    let engine = rt.engine_for(&run.id);
    if let Err(e) = scope_check(rt, &engine, &app, &qp, query) {
        return err(e);
    }
    if let Err(e) = authorize(
        rt,
        run,
        &app.name,
        &app.bundle_id,
        "find",
        None,
        None,
        None,
        None,
    ) {
        return err(e);
    }
    rt.set_meta(&run.id, "status", "observed");
    match web::tab(rt, run, &app, a) {
        Ok(Some(t)) => return web::find(rt, run, a, &app, t),
        Ok(None) => {}
        Err(e) => return err(e),
    }
    // find(menu="Edit") lists a menu; find(menu="") lists the menu bar.
    if let Some(m) = a.str("menu") {
        let path = if m.trim().is_empty() {
            Vec::new()
        } else {
            menu_path(m)
        };
        return match engine.menu_list(&qp, &path) {
            Ok(out) => {
                rt.log_ms(
                    &run.id,
                    &run.agent,
                    &app.name,
                    "find",
                    &format!("Listed the menu {m}"),
                    "ok",
                    None,
                    Some(started.elapsed().as_millis() as u64),
                );
                (vec![Content::text(out)], false)
            }
            Err(e) => engine_err(rt, run, &app.name, "find", e, &qp, query),
        };
    }
    let text = a.str("text").filter(|t| !t.trim().is_empty());
    let role = a.str("role").filter(|t| !t.trim().is_empty());
    if text.is_none() && role.is_none() {
        return err("Give `text`, `role`, `menu`, or a combination.");
    }
    let limit = a.u32("limit").unwrap_or(30) as usize;
    match engine.find(&qp, text, role, a.u32("within"), limit) {
        Ok(mut out) => {
            match web::page_urls(rt, &app, &engine, &qp, false) {
                Err(e) => return engine_err(rt, run, &app.name, "find", e, &qp, query),
                Ok(urls) => {
                    if let Err(e) = web::pages_ok(rt, run, &app, &urls) {
                        return err(e);
                    }
                }
            }
            name_window(rt, run, &app, &engine, &qp);
            if rt.settings().privacy.redact_secrets {
                out = anycu_policy::redact(&out);
            }
            rt.log_ms(
                &run.id,
                &run.agent,
                &app.name,
                "find",
                out.lines().next().unwrap_or(""),
                "ok",
                None,
                Some(started.elapsed().as_millis() as u64),
            );
            ok(out.replace(&qp, query))
        }
        Err(e) => engine_err(rt, run, &app.name, "find", e, &qp, query),
    }
}

/// The window a read went to, in the call's facts (as `get_app_state` and every action have it).
fn name_window(
    rt: &Runtime,
    run: &RunInfo,
    app: &anycu_engine::AppInfo,
    engine: &anycu_engine::Engine,
    qp: &str,
) {
    if let Some((pid, wid, title)) = engine.bound_window(qp) {
        rt.set_window_meta(&run.id, &app.name, Some(pid), wid, &title);
    }
}

fn wait_for(rt: &Runtime, run: &RunInfo, a: &Args) -> Out {
    let r = wait_for_result(rt, run, a);
    rt.set_meta(
        &run.id,
        "status",
        if r.is_error { "not_seen" } else { "observed" },
    );
    (vec![Content::text(r.render(rt, run))], r.is_error)
}

fn wait_for_result(rt: &Runtime, run: &RunInfo, a: &Args) -> ActResult {
    let started = Instant::now();
    let query = match a.req("app") {
        Ok(q) => q,
        Err(e) => return ActResult::error(e),
    };
    let app = match find_app_checked(rt, run, query) {
        Ok(app) => app,
        Err(e) => return ActResult::error(e.to_string()),
    };
    if Policy::for_program(&rt.settings(), &run.program).is_blocked(&app.bundle_id) {
        return ActResult::error(anycu_policy::not_found(query));
    }
    let qp = pin(&app);
    let engine = rt.engine_for(&run.id);
    if let Err(e) = scope_check(rt, &engine, &app, &qp, query) {
        return ActResult::error(e);
    }
    if let Err(e) = authorize(
        rt,
        run,
        &app.name,
        &app.bundle_id,
        "wait_for",
        None,
        None,
        None,
        None,
    ) {
        return ActResult::error(e);
    }
    // wait_for(user=…): the user does a step in the window, and the call waits for them.
    let step = match a.0.get("user").filter(|u| !u.is_null()) {
        Some(u) => match handoff::user_step(u.as_str().unwrap_or_default()) {
            Ok(s) => Some(s),
            Err(e) => return ActResult::error(e),
        },
        None => None,
    };
    match web::tab(rt, run, &app, a) {
        Ok(Some(t)) => {
            return match step {
                Some(s) => web::hand(rt, run, &app, &t, query).ask_user(&s),
                None => web::wait(rt, run, a, &app, t, query),
            };
        }
        Ok(None) => {}
        Err(e) => return ActResult::error(e),
    }
    if let Some(s) = step {
        return window_hand(rt, run, &app, query, &engine, &qp).ask_user(&s);
    }
    let timeout = a.f64("timeout").unwrap_or(10.0).clamp(0.1, 30.0);
    let text = a.str("text").filter(|t| !t.trim().is_empty());
    let role = a.str("role").filter(|t| !t.trim().is_empty());
    let gone = a.bool("gone");
    // Checked in steps so Pause and Stop still work while waiting.
    let deadline = Instant::now() + Duration::from_secs_f64(timeout);
    let mut last = None;
    loop {
        if let Err(e) = rt.gate(&run.id) {
            return ActResult::error(e);
        }
        match engine.wait_check(&qp, text, role, gone, &mut last) {
            Ok(Some(o)) => {
                if let Err(e) = page_check(rt, run, &engine, &app, &qp, query) {
                    return ActResult::error(e);
                }
                name_window(rt, run, &app, &engine, &qp);
                let summary = format!(
                    "{} (after {:.1} s, window id {})",
                    o.text,
                    started.elapsed().as_secs_f64(),
                    o.window.map_or(0, |w| w.1)
                );
                rt.log_ms(
                    &run.id,
                    &run.agent,
                    &app.name,
                    "wait_for",
                    &summary,
                    "ok",
                    None,
                    Some(started.elapsed().as_millis() as u64),
                );
                let mut view = o.after.map(|v| (v, query.to_string()));
                if let Some((v, _)) = view.as_mut()
                    && rt.settings().privacy.redact_secrets
                {
                    v.tree = anycu_policy::redact(&v.tree);
                    for r in v.rows.iter_mut() {
                        r.1 = anycu_policy::redact(&r.1);
                    }
                }
                return ActResult {
                    text: anycu_policy::redact(&summary),
                    is_error: false,
                    status: "verified",
                    surface: None,
                    view,
                    check_changed: false,
                    focus_on_target: None,
                };
            }
            Ok(None) => {}
            Err(e) => {
                // A window that closed while it was waited for stops the wait: it never
                // goes on in whichever window the app has in front.
                if matches!(e, EngineError::TargetClosed(_)) {
                    rt.update_run(&run.id, |r| {
                        r.window_id = None;
                        r.last_shot = None;
                        r.last = "Stopped: its window closed".into();
                    });
                }
                let (c, _) = engine_err(rt, run, &app.name, "wait_for", e, &qp, query);
                return ActResult::error(match &c[0] {
                    Content::Text { text } => text.clone(),
                    _ => String::new(),
                });
            }
        }
        if Instant::now() > deadline {
            let what = match (text, role) {
                (Some(t), Some(r)) => format!("a {r} with \"{t}\""),
                (Some(t), None) => format!("\"{t}\""),
                (None, Some(r)) => format!("a {r}"),
                (None, None) => {
                    return ActResult::error(format!(
                        "The window was still changing after {timeout:.1} s."
                    ));
                }
            };
            let look = format!("Call get_app_state(\"{query}\") to see what is there.");
            return ActResult::error(format!(
                "Waited {timeout:.1} s: {what} {}. {}",
                if gone {
                    "is still there (or the window couldn't be read completely, so AnyCU can't say it is gone)"
                } else {
                    "is not there yet"
                },
                engine.no_page(&qp).unwrap_or(&look)
            ));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Whether a batch step acts wherever the last step left things (the keyboard focus, the
/// layout under a pixel) instead of on an element it names itself.
fn depends_on_previous(tool: &str, args: &Args) -> bool {
    let named = args.u32("element_index").is_some()
        || args.u32("from_element_index").is_some()
        || args.str("menu").is_some_and(|m| !m.trim().is_empty());
    match tool {
        "press_key" | "type_text" | "paste" | "click" | "scroll" | "drag" => !named,
        _ => false,
    }
}

/// Several actions in one call, in order. Each step goes through the same checks and
/// approvals as on its own. The batch stops at the first step that fails or is
/// declined, and before a step that depends on the one before it when that one's effect
/// wasn't seen (a click that should have moved the focus, then keys with no element of
/// their own). The result says which steps ran.
fn batch(rt: &Runtime, run: &RunInfo, a: &Args) -> Out {
    let query = match a.req("app") {
        Ok(q) => q.to_string(),
        Err(e) => return err(e),
    };
    let steps = match a.0.get("steps") {
        Some(Value::Array(s)) if !s.is_empty() => s.clone(),
        _ => return err("Give `steps`: a list of {\"tool\": …, …arguments}."),
    };
    if steps.len() > 20 {
        return err("A batch takes at most 20 steps.");
    }
    let total = steps.len();
    let mut lines = Vec::new();
    let mut last_view: Option<(View, String)> = None;
    let mut last_surface: Option<Surface> = None;
    let mut failed = false;
    // Steps whose input went out (fully or in part).
    let mut ran = 0usize;
    // The last step that ran: (tool, effect not seen, app didn't confirm).
    let mut prev: Option<(String, bool, bool)> = None;
    let not_run = |i: usize| -> Option<String> {
        (i + 1 < total).then(|| {
            if i + 2 == total {
                format!("Step {total} was not run.")
            } else {
                format!("Steps {}–{total} were not run.", i + 2)
            }
        })
    };
    for (i, step) in steps.iter().enumerate() {
        let Some(obj) = step.as_object() else {
            lines.push(format!("{}. Not an object; stopped.", i + 1));
            failed = true;
            break;
        };
        let tool = obj.get("tool").and_then(Value::as_str).unwrap_or("");
        if let Some(e) = Args(step).wrong_type(tool) {
            lines.push(format!("{}. {e}", i + 1));
            failed = true;
            break;
        }
        if !(ACTIONS.contains(&tool) || tool == "wait_for") {
            lines.push(format!(
                "{}. \"{tool}\" can't be used in a batch (use {} or wait_for); stopped.",
                i + 1,
                ACTIONS.join(", ")
            ));
            failed = true;
            break;
        }
        let mut args = obj.clone();
        args.remove("tool");
        args.entry("app")
            .or_insert_with(|| Value::String(query.clone()));
        let v = Value::Object(args);
        let sa = Args(&v);
        // A step that acts wherever the last one left things doesn't go out when that
        // step's effect wasn't seen: it could act somewhere else. Keys after keys go to
        // the same focus either way; an app that didn't confirm the last step may still
        // be working on it.
        if let Some((ptool, unseen, unconfirmed)) = &prev
            && depends_on_previous(tool, &sa)
            && (*unconfirmed
                || (*unseen && !matches!(ptool.as_str(), "press_key" | "type_text" | "paste")))
        {
            lines.push(format!(
                "{}. {tool}: not sent. Step {}'s effect wasn't {}, and this step has no element_index of its own: it would act wherever that step left things. Check the window (the rows below, or get_app_state), then send the remaining steps.",
                i + 1,
                i,
                if *unconfirmed { "confirmed by the app" } else { "seen" }
            ));
            lines.extend(not_run(i));
            failed = true;
            break;
        }
        if let Err(e) = rt.gate(&run.id) {
            lines.push(format!("{}. {e}", i + 1));
            failed = true;
            break;
        }
        let r = if tool == "wait_for" {
            wait_for_result(rt, run, &sa)
        } else {
            act(rt, run, tool, &sa)
        };
        lines.push(format!("{}. {tool}: {}", i + 1, r.text));
        if !matches!(r.status, "withheld" | "handed_over") {
            ran += 1;
        }
        if r.view.is_some() {
            last_view = r.view.clone();
        }
        if r.surface.is_some() || tool != "wait_for" {
            last_surface = r.surface.clone();
        }
        // After a step the user did instead, the window is not the one the next steps were for.
        if r.is_error || (r.status == "handed_over" && i + 1 < total) {
            lines.extend(not_run(i).map(|n| format!("Stopped: {n}")));
            failed = true;
            break;
        }
        if tool != "wait_for" {
            prev = Some((tool.to_string(), r.uncertain(), r.status == "unconfirmed"));
        }
    }
    let status = match (failed, ran) {
        (false, _) => "completed",
        (true, 0) => "withheld",
        (true, _) => "partial",
    };
    rt.set_meta(&run.id, "status", status);
    rt.set_meta_value(&run.id, "steps_run", Value::from(ran));
    rt.set_meta_value(&run.id, "steps_total", Value::from(total));
    if failed {
        lines.insert(
            0,
            format!(
                "Batch stopped: input went out for {ran} of {}.",
                anycu_engine::counted(total, "step")
            ),
        );
    }
    let mut text = lines.join("\n");
    let mut skip: &[u32] = &[];
    if let Some(s) = &last_surface {
        let mut t = s.text.trim_end().to_string();
        if rt.settings().privacy.redact_secrets {
            t = anycu_policy::redact(&t);
        }
        text = join(&text, &t);
        skip = &s.refs;
    }
    if let Some((v, q)) = &last_view {
        text = join(&text, &view_text(rt, run, v, q, skip));
    }
    (vec![Content::text(text)], failed)
}

#[cfg(test)]
mod batch_tests {
    #[test]
    fn a_refusal_hides_a_secret_in_a_label() {
        use super::{Content, EngineError, Runtime, engine_err};
        let dir = std::env::temp_dir().join(format!("us-refusal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = Runtime::new_unsigned(&dir);
        let run = rt.run_info(&rt.start_run("Codex", "codex")).unwrap();
        let refuse = || {
            let e = EngineError::Stale(
                "[3] Button \"Pay with 4111 1111 1111 1111\" changed. Nothing was done.".into(),
            );
            let (c, failed) = engine_err(&rt, &run, "Notes", "click", e, "pid:1", "Notes");
            assert!(failed);
            let Content::Text { text } = &c[0] else {
                panic!()
            };
            text.clone()
        };
        let told = refuse();
        assert!(
            told.contains("Pay with [redacted]") && !told.contains("4111"),
            "{told}"
        );
        // With the setting off the agent reads it, as it reads the row; the log never has it.
        rt.update_settings(|s| s.privacy.redact_secrets = false);
        assert!(refuse().contains("4111 1111 1111 1111"));
        let log = rt.inner.journal.entries(1, 50);
        let logged: Vec<_> = log.iter().filter(|e| e.tool == "click").collect();
        assert_eq!(logged.len(), 2);
        for e in logged {
            assert!(e.summary.contains("Pay with [redacted]"), "{}", e.summary);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_lines_of_a_scrolled_page() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Page text around a list whose rows overlap; the speaker's name repeats.
        let prev = v(&[
            "Title", "Ann", "one", "Bob", "two", "Ann", "three", "Footer",
        ]);
        let cur = v(&[
            "Title", "Ann", "three", "Bob", "four", "Ann", "five", "Footer",
        ]);
        assert_eq!(
            super::new_lines(&prev, &cur),
            v(&["Bob", "four", "Ann", "five"])
        );
        // Nothing in common: all of it is new.
        assert_eq!(
            super::new_lines(&v(&["a", "b"]), &v(&["c", "d"])),
            v(&["c", "d"])
        );
        // The same read again: nothing new.
        assert!(super::new_lines(&prev, &prev).is_empty());
    }

    use super::{Args, Content, Runtime, depends_on_previous};
    use serde_json::json;

    thread_local! {
        /// For the calls of this thread the Mac is locked.
        pub(super) static MAC_LOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    #[test]
    fn nothing_runs_while_the_mac_is_locked() {
        let dir = std::env::temp_dir().join(format!("us-locked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = Runtime::new_unsigned(&dir);
        let run = rt.start_run("Codex", "codex");
        MAC_LOCKED.set(true);
        let mut tried = 0;
        // (list_apps looks into no app.)
        for t in anycu_protocol::tools()
            .iter()
            .filter(|t| t["name"] != "list_apps")
        {
            let name = t["name"].as_str().unwrap();
            let (said, failed) = super::run_tool(&rt, &run, name, &json!({"app": "TextEdit"}));
            let Content::Text { text } = &said[0] else {
                panic!()
            };
            assert!(failed && text == super::LOCKED, "{name}: {text}");
            tried += 1;
        }
        assert_eq!(tried, 15);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A step that names its element checks that element itself; one that doesn't acts
    /// wherever the step before left the focus or the layout.
    #[test]
    fn steps_without_an_element_depend_on_the_one_before() {
        let dep = |tool: &str, v: serde_json::Value| depends_on_previous(tool, &Args(&v));
        assert!(dep("press_key", json!({"key": "Return"})));
        assert!(dep("type_text", json!({"text": "hello"})));
        assert!(dep("paste", json!({"text": "hello"})));
        assert!(dep("click", json!({"x": 10, "y": 20})));
        assert!(!dep(
            "type_text",
            json!({"text": "hello", "element_index": 4})
        ));
        assert!(!dep("click", json!({"element_index": 4})));
        assert!(!dep("click", json!({"menu": "Edit > Copy"})));
        assert!(!dep("set_value", json!({"element_index": 4, "value": "x"})));
        assert!(!dep("wait_for", json!({"text": "Done"})));
    }
}

#[cfg(test)]
mod diff_tests {
    use super::{diff_rows, tree_diff};

    fn rows(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn diffs() {
        let a = rows(&[
            ("0<None", "[0] Window"),
            ("1<Some(0)", " [1] TextField value=\"a\""),
            ("2<Some(0)", " [2] Button \"OK\""),
            ("3<Some(0)", " [3] Button \"No\""),
        ]);
        assert!(tree_diff(&a, &a).unwrap().starts_with("No change"));
        let mut b = a.clone();
        b[1].1 = " [1] TextField value=\"ab\"".into();
        let d = tree_diff(&a, &b).unwrap();
        assert!(
            d.contains("1 changed row")
                && d.contains("[1] TextField value=\"ab\"")
                && !d.contains("OK")
        );
        // An element replaced by a new one: shown as gone and new.
        let mut c = a.clone();
        c[2] = ("9<Some(0)".into(), " [9] Button \"Done\"".into());
        let (lines, n) = diff_rows(&a, &c).unwrap();
        assert_eq!(n, 2);
        assert!(lines.iter().any(|l| l.starts_with("+ [9]")));
        assert!(lines.iter().any(|l| l == "Removed: [2]"));
        // Runs of removed rows are told as ranges.
        let gone = rows(&[
            ("0", "[0] W"),
            ("1", " [1] A"),
            ("2", " [2] B"),
            ("3", " [3] C"),
            ("5", " [5] D"),
        ]);
        let (lines, _) = diff_rows(&gone, &rows(&[("0", "[0] W")])).unwrap();
        assert_eq!(lines, ["Removed: [1]–[3], [5]"]);
        // Most rows changed: the whole tree.
        let mut e = a.clone();
        for r in e.iter_mut() {
            r.1.push_str(" focused");
        }
        assert!(tree_diff(&a, &e).is_none());
    }
}

#[cfg(test)]
mod scope_tests {
    use super::finder_outside_scope;

    #[test]
    fn finder_scope_check() {
        let roots = vec![
            "/Volumes/Dev/finder-bench".to_string(),
            "/Volumes/Drive".to_string(),
        ];
        let folder = Some("/Volumes/Dev/finder-bench/Bench Downloads");
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let urls = s(&[
            "/Volumes/Dev/finder-bench/Bench Downloads/Zara Sa.flac",
            "/Volumes/Drive",
        ]);
        assert_eq!(finder_outside_scope(&roots, folder, &urls), None);
        // A folder elsewhere is still refused, also when it is a parent's sibling.
        let away = s(&["/Users/someone/Documents"]);
        assert!(
            finder_outside_scope(&roots, folder, &away)
                .unwrap()
                .contains("Documents")
        );
        let sibling = s(&["/Volumes/Dev/other"]);
        assert!(finder_outside_scope(&roots, folder, &sibling).is_some());
        // A parent outside the path bar (the engine leaves out only the path bar's).
        assert!(finder_outside_scope(&roots, folder, &s(&["/Volumes/Dev"])).is_some());
        // The window's folder itself outside the roots.
        assert_eq!(
            finder_outside_scope(&roots, Some("/Users/someone"), &[]),
            Some(String::new())
        );
        assert_eq!(finder_outside_scope(&roots, None, &[]), Some(String::new()));
    }
}

#[cfg(test)]
mod shot_tests {
    use super::reusable_shot;

    /// An unchanged read logs the last shot only when it is of the same window, still on
    /// disk, and screenshots are still kept.
    #[test]
    fn reuse_only_this_windows_kept_shot() {
        let on_disk = |f: &str| f == "a.jpg";
        assert_eq!(
            reusable_shot(Some("a.jpg"), Some(1), 1, true, on_disk).as_deref(),
            Some("a.jpg")
        );
        assert_eq!(
            reusable_shot(Some("a.jpg"), Some(1), 2, true, on_disk),
            None
        );
        assert_eq!(
            reusable_shot(Some("a.jpg"), Some(1), 1, false, on_disk),
            None
        );
        assert_eq!(
            reusable_shot(Some("b.jpg"), Some(1), 1, true, on_disk),
            None
        );
        assert_eq!(reusable_shot(None, Some(1), 1, true, on_disk), None);
    }
}

#[cfg(test)]
mod menu_tests {
    #[test]
    fn menu_paths() {
        assert_eq!(
            super::menu_path("Edit > Transformations > Make Upper Case"),
            ["Edit", "Transformations", "Make Upper Case"]
        );
        assert_eq!(
            super::menu_path(" File › Export as PDF… "),
            ["File", "Export as PDF…"]
        );
        assert_eq!(super::menu_path("View→Zoom In"), ["View", "Zoom In"]);
        assert!(super::menu_path(" > ").is_empty());
    }
}

#[cfg(test)]
mod permission_tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn names_what_is_missing_and_asks_once() {
        let asked = AtomicBool::new(false);
        let no = || false;
        assert!(permissions_pending(true, true, false, &asked, no, no).is_none());
        let m = permissions_pending(false, true, false, &asked, no, no).unwrap();
        assert!(m.contains("Accessibility permission") && m.contains("Call this tool again"));
        assert!(
            permissions_pending(true, false, false, &asked, no, no)
                .unwrap()
                .contains("Screen Recording")
        );
        assert!(
            permissions_pending(false, false, false, &asked, no, no)
                .unwrap()
                .contains("Accessibility and Screen Recording")
        );
        // macOS 27.3 has another pane for it, and shows no prompt.
        let m = permissions_pending(false, true, true, &asked, no, no).unwrap();
        assert!(m.contains("System & App Protection Override permission is still pending"));
        assert!(!m.contains("has been asked") && m.contains("Settings → General"));
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hold_is_capped_and_only_positive() {
        let h = |v: Value| hold(&Args(&v));
        assert_eq!(h(json!({})), None);
        assert_eq!(h(json!({"duration": 0})), None);
        assert_eq!(h(json!({"duration": -1})), None);
        assert_eq!(
            h(json!({"duration": 1.5})),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(h(json!({"duration": 60})), Some(Duration::from_secs(5)));
    }

    #[test]
    fn gesture_names_the_kind_of_click_and_the_scroll() {
        let g = |tool: &str, v: Value| gesture(tool, &Args(&v));
        assert_eq!(g("click", json!({})), "");
        assert_eq!(g("click", json!({"click_count": 2})), "double");
        assert_eq!(
            g("click", json!({"button": "right", "click_count": 2})),
            "right"
        );
        assert_eq!(g("click", json!({"duration": 1.5})), "hold:1500");
        assert_eq!(g("scroll", json!({"direction": "down"})), "down");
        assert_eq!(g("type_text", json!({"direction": "down"})), "");
    }
}

#[cfg(test)]
mod browser_tests {
    use super::*;
    use anycu_engine::AppInfo;

    #[test]
    fn the_agent_is_told_what_becomes_of_its_window() {
        assert!(end_note(true, true).contains("closed for you when your turn ends"));
        assert_eq!(end_note(true, false), "");
        assert!(end_note(false, true).contains("when your agent quits"));
        assert!(!end_note(false, true).contains("still blank"));
        assert!(end_note(false, false).contains("only if it is still blank"));
    }

    fn app(name: &str, bundle: &str, pid: Option<i32>) -> AppInfo {
        AppInfo {
            name: name.into(),
            bundle_id: bundle.into(),
            pid,
            running: pid.is_some(),
            path: Some(format!("/Applications/{name}.app")),
        }
    }

    #[test]
    fn a_page_without_an_app_opens_in_the_default_browser() {
        let known = |a: &AppInfo| anycu_policy::is_browser(&a.bundle_id);
        let safari = || Some(app("Safari", "com.apple.Safari", None));
        let chrome = app("Google Chrome", "com.google.Chrome", None);
        let firefox = app("Firefox", "org.mozilla.firefox", Some(7));
        let notes = app("Notes", "com.apple.Notes", Some(3));
        let running = [notes.clone(), firefox.clone()];
        // A known browser, running or not; the copy macOS opens links with when two run.
        let pick = pick_browser(Some(chrome.clone()), &running, safari(), known);
        assert_eq!(pick, Some((chrome.clone(), true)));
        let mut copy = app("Google Chrome", "com.google.Chrome", Some(8));
        copy.path = Some("/tmp/Google Chrome.app".into());
        let real = app("Google Chrome", "com.google.Chrome", Some(9));
        let two = [copy.clone(), real.clone()];
        let pick = pick_browser(Some(chrome.clone()), &two, safari(), known);
        assert_eq!(pick, Some((real, true)));
        // Only one of them may be used (a test's scope).
        let pick = pick_browser(Some(chrome.clone()), &two, safari(), |a| a.pid == Some(8));
        assert_eq!(pick, Some((copy, true)));
        // A link router: the browser most in front, else Safari.
        let router = || Some(app("Velja", "com.sindresorhus.Velja", Some(2)));
        let pick = pick_browser(router(), &running, safari(), known);
        assert_eq!(pick, Some((firefox, false)));
        let pick = pick_browser(router(), &[notes], safari(), known);
        assert_eq!(
            pick.map(|(b, d)| (b.name, d)),
            Some(("Safari".into(), false))
        );
        // Nothing that may be used: nothing opens.
        assert_eq!(pick_browser(Some(chrome), &[], safari(), |_| false), None);
    }
}
