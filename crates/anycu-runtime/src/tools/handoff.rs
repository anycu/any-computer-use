//! Hand-offs: a step in the agent's window that the user does themselves (a sign-in, or what
//! `wait_for(user=…)` asks for) while the agent's call waits. The card is an approval card with
//! a second stage: "Show page" brings the window or tab to the front, "Done" ends the wait.

use super::*;
use crate::{Ended, Shows};
use anycu_policy::{AskKind, one_line, quoted};

/// Why an action doesn't go out.
pub(super) enum Stop {
    /// Refused or declined.
    No(String),
    /// The user did the step instead: what is known about it.
    Done(String),
}

impl Stop {
    pub(super) fn text(self) -> String {
        match self {
            Stop::No(t) | Stop::Done(t) => t,
        }
    }
}

/// How the agent's place is read: a window through Accessibility, or a tab through the extension.
pub(super) enum Route<'a> {
    Window { engine: &'a Engine, qp: &'a str },
    Tab(&'a web::Tab),
}

/// A sign-in card's text once the user was shown the page: the sentence about "Let it continue"
/// (policy `hand_off`, the rest of its line) goes with that button.
pub(crate) fn after_show(detail: &str) -> String {
    const NEVER: &str = "AnyCU never types passwords.";
    let cut = detail.find(&format!("{NEVER} \"Let it continue\" "));
    let Some(at) = cut.map(|i| i + NEVER.len()) else {
        return detail.into();
    };
    let end = detail[at..].find('\n').map_or(detail.len(), |n| at + n);
    format!("{}{}", &detail[..at], &detail[end..])
}

/// The agent's window or tab in one app, as something to hand to the user.
pub(super) struct Hand<'a> {
    pub(super) rt: &'a Runtime,
    pub(super) run: &'a RunInfo,
    pub(super) app: &'a anycu_engine::AppInfo,
    /// The app as the agent wrote it.
    pub(super) query: &'a str,
    pub(super) route: Route<'a>,
}

/// One look at the place while the user is busy in it.
#[derive(Debug, Clone, PartialEq)]
enum Look {
    /// It closed.
    Closed,
    /// It can't be told now (busy, a dialog, the Mac is locked).
    Unknown,
    /// Whether it shows a password field, and the tab's website.
    Shows(bool, Option<String>),
}

/// Decides from the looks when a sign-in is over without the user saying so.
#[derive(Default)]
struct Watch {
    /// The website when a password field was first seen (none seen: only Done ends the wait).
    seen: Option<Option<String>>,
    misses: u32,
    /// The place could be read once.
    looked: bool,
}

impl Watch {
    /// Whether the next look may search for a password field: until one look could tell, and
    /// again when the one that was seen is gone. (Not every second: that keeps a large page busy.)
    fn searches(&self) -> bool {
        !self.looked || self.seen.is_some()
    }

    fn over(&mut self, l: Look) -> bool {
        let (password, site) = match l {
            Look::Closed => return true,
            Look::Unknown => return false,
            Look::Shows(p, s) => (p, s),
        };
        self.looked = true;
        let Some(first) = &self.seen else {
            if password {
                self.seen = Some(site);
            }
            return false;
        };
        if *first != site {
            return true;
        }
        // Twice in a row: a page redrawing its form has none for a moment.
        self.misses = if password { 0 } else { self.misses + 1 };
        self.misses >= 2
    }
}

/// Whether an action that could submit a sign-in form counts as a sign-in step: unless it is
/// known that no password field shows.
pub(super) fn may_be_sign_in(shown: Option<bool>) -> bool {
    shown != Some(false)
}

/// Where a card's step is: the website, or else the app, with the window's title only as the
/// window's own words (a page writes its title freely).
fn place(app: &str, site: Option<&str>, title: Option<&str>) -> String {
    match (site, title.and_then(quoted)) {
        (Some(s), _) => format!("{s} in {app}"),
        (None, Some(t)) => format!("{app}, window {t}"),
        (None, None) => app.to_string(),
    }
}

impl Hand<'_> {
    /// `search`: see `Watch::searches`.
    fn look(&self, search: bool) -> Look {
        if locked(self.rt) {
            return Look::Unknown;
        }
        match &self.route {
            Route::Window { engine, qp } => match engine.password_still(qp, search) {
                Ok(Some(p)) => Look::Shows(p, None),
                Err(EngineError::TargetClosed(_)) => Look::Closed,
                _ => Look::Unknown,
            },
            Route::Tab(t) => match web::tab_url(self.rt, t) {
                Err(_) => Look::Unknown,
                Ok(None) => Look::Closed,
                Ok(Some(url)) => match web::password_shown(self.rt, t) {
                    Some(p) => Look::Shows(p, web::site(&url)),
                    None => Look::Unknown,
                },
            },
        }
    }

    /// The website the place shows, when it is one page of a browser.
    pub(super) fn site(&self) -> Option<String> {
        match &self.route {
            Route::Window { engine, qp } if anycu_policy::is_browser(&self.app.bundle_id) => {
                match engine.page_urls(qp, false).ok()?.as_slice() {
                    [url] => web::site(url),
                    _ => None,
                }
            }
            Route::Window { .. } => None,
            Route::Tab(t) => web::site(&web::tab_url(self.rt, t).ok()??),
        }
    }

    fn title(&self) -> Option<String> {
        match &self.route {
            Route::Window { engine, qp } => engine.bound_window(qp).map(|w| w.2),
            Route::Tab(t) => web::tab_title(self.rt, t),
        }
    }

    /// The line a read of a page with a password field ends with ("" for any other).
    pub(super) fn note(&self) -> String {
        let shown = match &self.route {
            Route::Window { engine, qp } => engine.password_shown(qp).ok().flatten(),
            Route::Tab(t) => web::password_shown(self.rt, t),
        };
        if shown != Some(true) {
            return String::new();
        }
        if !self.rt.settings().approvals.hands_off_sign_ins() {
            return "\nThis page asks for a sign-in. AnyCU never types passwords; if one is already filled in you may continue.".into();
        }
        format!(
            "\nThis page asks for a sign-in. Signing in is the user's step: act on the form, or call wait_for with user=\"Sign in to {}\", and AnyCU asks them. Your call waits until they are done.",
            self.site().unwrap_or_else(|| self.app.name.clone())
        )
    }

    /// Shows the card and waits. `Ok`: the agent's own action goes ahead.
    pub(super) fn ask(
        &self,
        tool: &str,
        kind: AskKind,
        title: &str,
        detail: &str,
    ) -> Result<(), Stop> {
        let AskKind::HandOff {
            can_continue,
            asked,
        } = kind
        else {
            return Err(Stop::No("Nothing was done.".into()));
        };
        let detail = format!(
            "{}. {detail}",
            place(
                &self.app.name,
                self.site().as_deref(),
                self.title().as_deref()
            )
        );
        let detail = detail.trim_end();
        let shows = match &self.route {
            Route::Window { engine, qp } => {
                let (pid, wid) = engine.target_window(qp).unwrap_or_default();
                Shows::Window(pid, wid)
            }
            Route::Tab(_) => Shows::Tab(self.run.id.clone()),
        };
        let mut watch = Watch::default();
        let fresh = self
            .rt
            .run_info(&self.run.id)
            .unwrap_or_else(|| self.run.clone());
        let (ended, front) = self.rt.ask_card(
            &fresh,
            &self.app.name,
            &self.app.bundle_id,
            kind,
            title,
            detail,
            false,
            Some(shows),
            &mut || watch.over(self.look(watch.searches())),
        );
        let log = |what: &str, decision: &str| {
            self.rt.log(
                &self.run.id,
                &self.run.agent,
                &self.app.name,
                tool,
                &format!("{title}. {detail} {what}"),
                decision,
                None,
            );
        };
        let who = if asked {
            "The user was asked to do this"
        } else {
            "The user was handed the sign-in"
        };
        let why = match ended {
            Ended::Answer(Answer::AllowOnce | Answer::AllowAlways) if can_continue => {
                log("You let it continue.", "approved once");
                return Ok(());
            }
            Ended::Answer(Answer::AllowOnce | Answer::AllowAlways | Answer::Done) => {
                log("You said you are done.", "ok");
                self.give_back(front);
                return Err(Stop::Done(format!("{who} and says they are done.")));
            }
            Ended::Over => {
                log("The sign-in form is gone.", "ok");
                return Err(Stop::Done(format!("{who} and the sign-in form is gone.")));
            }
            // (A hand-off never goes to the chat.)
            Ended::Answer(Answer::Deny) | Ended::InChat(_) => {
                log("You said not now.", "declined");
                "declined".to_string()
            }
            Ended::GaveUp => {
                log(&format!("{} Nothing was done.", crate::GAVE_UP), "declined");
                "the agent stopped waiting".to_string()
            }
            Ended::TimedOut => {
                let s = self.rt.settings().approvals.timeout_seconds;
                log(&format!("No answer in {s} s."), "declined");
                format!("no answer in {s} s")
            }
        };
        Err(Stop::No(if asked {
            format!(
                "The user didn't do it ({why}). Nothing was done. Go on without it, or tell the user what you need."
            )
        } else {
            format!(
                "The user didn't sign in ({why}). Nothing was done. Don't try another way to sign in: go on without it, or tell the user what you need."
            )
        }))
    }

    /// The user pressed Done in the app they were taken to: the app they were in before comes
    /// back to the front. (The next read parks the agent's own browser window again.)
    fn give_back(&self, front: Option<i32>) {
        use anycu_engine::apps::front_pid;
        let Some(f) = front.filter(|f| Some(*f) != self.app.pid && front_pid() == self.app.pid)
        else {
            return;
        };
        self.rt.engine().bring_to_front(f);
        let end = Instant::now() + Duration::from_millis(500);
        while front_pid() != Some(f) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// What the agent gets once the user is done: `text`, and the place as it is now.
    pub(super) fn result(&self, text: String) -> ActResult {
        let (rt, run) = (self.rt, self.run);
        let mut r = ActResult {
            text,
            is_error: false,
            status: "handed_over",
            surface: None,
            view: None,
            check_changed: false,
            focus_on_target: None,
        };
        let now = rt
            .gate(&run.id)
            .and_then(|_| {
                if locked(rt) {
                    Err(LOCKED.into())
                } else {
                    Ok(())
                }
            })
            .and_then(|_| match &self.route {
                Route::Window { engine, qp } => self.window_now(engine, qp),
                Route::Tab(t) => web::view_now(rt, run, self.app, t, self.query),
            });
        match now {
            Ok(v) => {
                r.view = Some(v);
                r.text.push_str(&self.note());
            }
            Err(e) => {
                r.text = format!("{} {}", r.text, web::after_input(&e));
            }
        }
        r
    }

    /// The window's rows, read like get_app_state does (which also clears "the user changed
    /// this window").
    fn window_now(&self, engine: &Engine, qp: &str) -> Result<(View, String), String> {
        let (rt, run) = (self.rt, self.run);
        let say = |e: EngineError| e.to_string().replace(qp, self.query);
        // A window that closed is said, never replaced by the one the app has in front.
        engine.password_shown(qp).map_err(say)?;
        let s = engine.get_app_state(qp, None, false).map_err(say)?;
        rt.set_window_meta(
            &run.id,
            &s.app.name,
            s.app.pid,
            s.window.id,
            &s.window.title,
        );
        scope_check(rt, engine, &s.app, qp, self.query)?;
        page_check(rt, run, engine, self.app, qp, self.query)?;
        let mut v = View {
            wid: s.window.id,
            rows: s.rows,
            tree: s.tree,
        };
        if rt.settings().privacy.redact_secrets {
            v.tree = anycu_policy::redact(&v.tree);
            for r in v.rows.iter_mut() {
                r.1 = anycu_policy::redact(&r.1);
            }
        }
        Ok((v, self.query.to_string()))
    }

    /// `wait_for(user=…)`: the agent's own words on the card, then the same wait.
    pub(super) fn ask_user(&self, step: &str) -> ActResult {
        // The agent must have a place there, showing a page it may use.
        let usable = match &self.route {
            Route::Window { engine, qp } => engine
                .password_shown(qp)
                .and_then(|_| web::page_urls(self.rt, self.app, engine, qp, false))
                .map_err(|e| e.to_string().replace(qp, self.query))
                .and_then(|urls| web::pages_ok(self.rt, self.run, self.app, &urls)),
            Route::Tab(t) => web::usable(self.rt, self.run, self.app, t),
        };
        if let Err(e) = usable {
            return ActResult::error(e);
        }
        let kind = AskKind::HandOff {
            can_continue: false,
            asked: true,
        };
        let title = format!("{} asks you to: \"{step}\"", self.run.agent);
        match self.ask("wait_for", kind, &title, "") {
            Err(Stop::Done(how)) => ActResult {
                status: "verified",
                ..self.result(how)
            },
            Err(Stop::No(e)) => ActResult::error(e),
            Ok(()) => ActResult::error("Nothing was done."),
        }
    }
}

/// The `user` argument as the card shows it (in quotation marks, so it holds none itself).
pub(super) fn user_step(t: &str) -> Result<String, String> {
    let t = one_line(t).replace(['"', '“', '”'], "'");
    match t.chars().count() {
        0 => Err("Say in `user` what the user should do. Nobody was asked.".into()),
        1..=140 => Ok(t),
        n => Err(format!(
            "`user` takes at most 140 characters (this is {n}). Nobody was asked; say it shorter."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Event;
    use anycu_policy::{Pays, Terminal};
    use std::sync::{Arc, Mutex};

    #[test]
    fn the_users_step_is_one_plain_line_of_at_most_140_characters() {
        assert_eq!(
            user_step(" Solve\nthe \u{202e}CAPTCHA\u{7}\t“now” ").as_deref(),
            Ok("Solve the CAPTCHA 'now'")
        );
        assert!(user_step(" \n\u{200b}").is_err());
        assert!(user_step(&"é".repeat(140)).is_ok());
        assert!(user_step(&"é".repeat(141)).unwrap_err().contains("141"));
    }

    #[test]
    fn a_page_cant_choose_where_a_card_says_it_is() {
        let fake = "accounts.google.com – Sign in";
        // On a website: the site, whatever the page calls itself.
        assert_eq!(
            place("Google Chrome", Some("evil.example"), Some(fake)),
            "evil.example in Google Chrome"
        );
        // No site to name: the title is marked as the window's own words.
        assert_eq!(
            place("Google Chrome", None, Some(fake)),
            format!("Google Chrome, window \"{fake}\"")
        );
        let long = format!("a\". bank.example in Safari\n{}", "xyz ".repeat(23));
        let p = place("Notes", None, Some(&long));
        let title = p
            .strip_prefix("Notes, window \"")
            .and_then(|p| p.strip_suffix('"'))
            .unwrap();
        assert!(
            !title.contains(['"', '\n']) && title.chars().count() == 60,
            "{title}"
        );
        for empty in [None, Some(""), Some("\u{200b} ")] {
            assert_eq!(place("Notes", None, empty), "Notes");
        }
    }

    #[test]
    fn a_sign_in_is_over_when_its_password_field_stays_away() {
        let site = |s: &str| Some(s.to_string());
        let shows = |p: bool, s: &str| Look::Shows(p, site(s));
        // Never one there (a CAPTCHA, a list of accounts): only Done or closing ends it.
        let mut w = Watch::default();
        assert!(w.searches() && !w.over(Look::Unknown) && w.searches());
        for _ in 0..5 {
            assert!(!w.over(shows(false, "a.example")));
            assert!(!w.searches(), "one search when there is none");
        }
        assert!(!w.over(shows(false, "b.example")));
        assert!(w.over(Look::Closed));
        // There, then gone twice in a row; a redraw or an unreadable moment doesn't count.
        let mut w = Watch::default();
        for l in [
            shows(true, "a.example"),
            shows(false, "a.example"),
            shows(true, "a.example"),
            shows(false, "a.example"),
            Look::Unknown,
        ] {
            assert!(!w.over(l));
            assert!(w.searches(), "a page redrawing its form");
        }
        assert!(w.over(shows(false, "a.example")));
        // The tab went to another website.
        let mut w = Watch::default();
        assert!(!w.over(shows(true, "a.example")));
        assert!(w.over(shows(false, "b.example")));
    }

    #[test]
    fn only_plain_actions_on_the_page_could_submit_a_sign_in() {
        let info = |role: &str, label: &str, in_web: bool| TargetInfo {
            app: "Google Chrome".into(),
            bundle_id: "com.google.Chrome".into(),
            index: None,
            role: role.into(),
            label: label.into(),
            secure: false,
            effect: None,
            in_web,
            paste: false,
            document: None,
        };
        let may = |tool: &str, v: Value, t: &TargetInfo, bundle: &str| {
            let a = Args(&v);
            may_submit(tool, &a, a.str("key"), Some(t), bundle)
        };
        let chrome = "com.google.Chrome";
        let button = info("AXButton", "Sign in", true);
        let user = info("AXTextField", "Email", true);
        assert!(may("click", json!({}), &button, chrome));
        assert!(!may("click", json!({"button": "right"}), &button, chrome));
        assert!(!may("scroll", json!({}), &button, chrome));
        assert!(may("press_key", json!({"key": "Return"}), &user, chrome));
        assert!(!may("press_key", json!({"key": "Tab"}), &user, chrome));
        assert!(may("type_text", json!({"text": "ada\n"}), &user, chrome));
        assert!(!may("type_text", json!({"text": "ada"}), &user, chrome));
        // The address bar is not the page; in an app that is no browser every field counts.
        let bar = info("AXTextField", "Address and search bar", false);
        assert!(!may("press_key", json!({"key": "Return"}), &bar, chrome));
        assert!(may("press_key", json!({"key": "Return"}), &bar, "x.app"));
    }

    #[test]
    fn a_terminal_has_its_own_card_after_any_other() {
        let ask = |answer, pays, terminal| {
            let (rt, run, cards) = answering(Some(answer));
            let done = authorize_to(
                &rt,
                &run,
                "Google Chrome",
                "com.google.Chrome",
                "press_key",
                None,
                None,
                Some("Return"),
                None,
                None,
                None,
                pays,
                terminal,
            );
            let cards = cards.lock().unwrap().clone();
            (done.is_ok(), cards)
        };
        let pays = Some(Pays {
            name: "Place order",
            presses: true,
        });
        let (ok, cards) = ask(Answer::AllowOnce, pays, Terminal::Yes);
        assert!(ok && cards.len() == 2, "{cards:?}");
        assert!(cards[0].contains("Place order"), "{cards:?}");
        assert!(cards[1].contains("type into the terminal"), "{cards:?}");
        // A no to the first is a no.
        let (ok, cards) = ask(Answer::Deny, pays, Terminal::Yes);
        assert!(!ok && cards.len() == 1, "{cards:?}");
        let (ok, cards) = ask(Answer::AllowOnce, None, Terminal::Yes);
        assert!(ok && cards.len() == 1, "{cards:?}");
        let (ok, cards) = ask(Answer::AllowOnce, None, Terminal::No);
        assert!(ok && cards.is_empty(), "{cards:?}");
    }

    /// The cards a drag that stays inside `t` brings up, beside a password field.
    fn drag_cards(role: &str, label: &str) -> Vec<String> {
        let (rt, run, cards) = answering(Some(Answer::Deny));
        let t = inside_control(Some(TargetInfo {
            app: "Google Chrome".into(),
            bundle_id: "com.google.Chrome".into(),
            index: None,
            role: role.into(),
            label: label.into(),
            secure: false,
            effect: None,
            in_web: true,
            paste: false,
            document: None,
        }));
        if let Some(t) = &t {
            let app = anycu_engine::AppInfo {
                name: "Google Chrome".into(),
                bundle_id: t.bundle_id.clone(),
                pid: None,
                path: None,
                running: false,
            };
            let engine = rt.engine_for(&run.id);
            let hand = window_hand(&rt, &run, &app, "Google Chrome", &engine, "Google Chrome");
            let submits = may_submit("click", &Args(&json!({})), None, Some(t), &t.bundle_id);
            let _ = authorize_to(
                &rt,
                &run,
                &app.name,
                &app.bundle_id,
                "drag_inside",
                Some(t),
                None,
                None,
                None,
                None,
                Some((&hand, Some(submits))),
                None,
                Terminal::No,
            );
        }
        cards.lock().unwrap().clone()
    }

    #[test]
    fn a_drag_inside_one_control_is_judged_like_a_click_on_it() {
        for role in ["AXGroup", "AXImage", "AXTab"] {
            let c = drag_cards(role, "Sign in");
            assert!(
                c.len() == 1 && c[0].contains("needs you to sign in"),
                "{c:?}"
            );
            let c = drag_cards(role, "Place order");
            assert!(
                c.len() == 1 && c[0].contains("drag \"Place order\""),
                "{c:?}"
            );
        }
        // Data, a switch, and something without a name to judge it by.
        for (role, label) in [
            ("AXRow", "Sign in"),
            ("AXCell", "Place order"),
            ("AXCheckBox", "Sign in"),
            ("AXImage", ""),
            ("AXGroup", "Comments"),
        ] {
            assert_eq!(
                drag_cards(role, label),
                Vec::<String>::new(),
                "{role} {label}"
            );
        }
    }

    use serde_json::json;

    /// A runtime whose user gives `answer` to every card, and the cards shown.
    fn answering(answer: Option<Answer>) -> (Runtime, RunInfo, Arc<Mutex<Vec<String>>>) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("us-hand-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = Runtime::new_unsigned(&dir);
        let id = rt.start_run("Codex", "codex");
        let run = rt.run_info(&id).unwrap();
        let cards = Arc::new(Mutex::new(Vec::new()));
        let (r2, c2) = (rt.clone(), cards.clone());
        rt.set_listener(Some(Arc::new(move |e: &Event| {
            if let Event::Approval { approval } = e {
                c2.lock()
                    .unwrap()
                    .push(format!("{} | {}", approval.title, approval.detail));
                if let Some(a) = answer {
                    let (r3, id) = (r2.clone(), approval.id);
                    std::thread::spawn(move || r3.answer(id, a));
                }
            }
        })));
        (rt, run, cards)
    }

    /// The cards for one action in Chrome that would pay too, each answered with yes.
    fn paying_cards(
        tool: &str,
        target: TargetInfo,
        text: Option<&str>,
        effect: Option<Effect>,
        pays: Option<&str>,
        terminal: Terminal,
    ) -> Vec<String> {
        let (rt, run, cards) = answering(Some(Answer::AllowOnce));
        let name = "Google Chrome";
        let app = anycu_engine::AppInfo {
            name: name.into(),
            bundle_id: "com.google.Chrome".into(),
            pid: None,
            path: None,
            running: false,
        };
        let engine = rt.engine_for(&run.id);
        let hand = window_hand(&rt, &run, &app, name, &engine, name);
        let r = authorize_to(
            &rt,
            &run,
            name,
            &app.bundle_id,
            tool,
            Some(&target),
            text,
            (tool == "press_key").then_some("return"),
            effect.as_ref(),
            None,
            Some((&hand, Some(true))),
            pays.map(|name| Pays {
                name,
                presses: true,
            }),
            terminal,
        );
        assert!(r.is_ok());
        cards.lock().unwrap().clone()
    }

    fn on_page(role: &str, label: &str) -> TargetInfo {
        TargetInfo {
            app: "Google Chrome".into(),
            bundle_id: "com.google.Chrome".into(),
            index: None,
            role: role.into(),
            label: label.into(),
            secure: false,
            effect: None,
            in_web: true,
            paste: false,
            document: None,
        }
    }

    const ORDER: &str = "Press Return, which presses “Place order”";

    /// Return in an Open or Save panel asks what a click on the button it presses asks.
    #[test]
    fn a_key_that_presses_a_panels_button_is_judged_as_a_click_on_it() {
        let cards = |tool: &str, key: Option<&str>, label: &str| {
            let (rt, run, cards) = answering(Some(Answer::Deny));
            let button = TargetInfo {
                in_web: false,
                ..on_page("AXButton", label)
            };
            let r = authorize_to(
                &rt,
                &run,
                "TextEdit",
                "com.apple.TextEdit",
                tool,
                Some(&button),
                None,
                key,
                None,
                None,
                None,
                None,
                Terminal::No,
            );
            let asked = cards.lock().unwrap().clone();
            assert_eq!(r.is_ok(), asked.is_empty());
            asked
        };
        for (label, asks) in [("Delete", 1), ("Pay now", 1), ("Save", 0)] {
            let (tool, key) = judged_as("press_key", Some("Return"), true);
            let by_key = cards(tool, key, label);
            assert_eq!(by_key.len(), asks, "{label}: {by_key:?}");
            assert_eq!(by_key, cards("click", None, label));
        }
        // Any other key stays one.
        assert_eq!(
            judged_as("press_key", Some("Return"), false),
            ("press_key", Some("Return"))
        );
    }

    #[test]
    fn a_yes_to_sensitive_text_is_none_to_paying() {
        let field = on_page("AXTextField", "Card number");
        let card = Some("4242 4242 4242 4242\n");
        let c = paying_cards(
            "type_text",
            field.clone(),
            card,
            None,
            Some("Place order"),
            Terminal::No,
        );
        assert_eq!(c.len(), 2, "{c:?}");
        assert!(c[0].contains("a card number ending 4242"), "{c:?}");
        assert!(c[1].starts_with(ORDER), "{c:?}");
        // One question where there is only one.
        assert_eq!(
            paying_cards("type_text", field.clone(), card, None, None, Terminal::No).len(),
            1
        );
        let c = paying_cards(
            "type_text",
            field,
            Some("ada\n"),
            None,
            Some("Place order"),
            Terminal::No,
        );
        assert!(c.len() == 1 && c[0].starts_with(ORDER), "{c:?}");
    }

    /// The shared check's question, then paying, then the terminal: none is skipped.
    #[test]
    fn a_yes_skips_neither_paying_nor_the_terminal() {
        let c = paying_cards(
            "type_text",
            on_page("AXTextField", "Card number"),
            Some("4242 4242 4242 4242\n"),
            None,
            Some("Place order"),
            Terminal::Yes,
        );
        assert_eq!(c.len(), 3, "{c:?}");
        assert!(c[0].contains("a card number ending 4242"), "{c:?}");
        assert!(c[1].starts_with(ORDER), "{c:?}");
        assert!(c[2].contains("type into the terminal"), "{c:?}");
    }

    #[test]
    fn a_menus_paste_asks_about_the_clipboard_and_about_the_terminal() {
        let paste = TargetInfo {
            paste: true,
            ..on_page("AXMenuItem", "Paste")
        };
        let cards = |t| paying_cards("click", paste.clone(), None, None, None, t);
        let c = cards(Terminal::Yes);
        assert_eq!(c.len(), 2, "{c:?}");
        assert!(!c[0].contains("type into the terminal"), "{c:?}");
        assert!(c[1].contains("type into the terminal"), "{c:?}");
        assert_eq!(cards(Terminal::No), c[..1]);
    }

    #[test]
    fn a_yes_for_a_terminal_lasts_for_one_call_in_every_app() {
        for (app, terminal) in [
            ("com.microsoft.VSCode", Terminal::Yes),
            ("dev.zed.Zed", Terminal::Maybe),
        ] {
            let (rt, run, cards) = answering(Some(Answer::AllowOnce));
            for n in 1..=2 {
                let r = authorize_to(
                    &rt,
                    &run,
                    "Editor",
                    app,
                    "press_key",
                    None,
                    None,
                    Some("down"),
                    None,
                    None,
                    None,
                    None,
                    terminal,
                );
                assert!(r.is_ok());
                assert_eq!(cards.lock().unwrap().len(), n, "{app}");
            }
        }
    }

    /// What the policy tells apart (`chat_answers_what_every_mode_asks_only_in_autonomous_or_by_opt_in_and_never_a_sign_in`) is what
    /// goes to the chat.
    #[test]
    fn what_every_mode_asks_goes_to_the_chat_only_by_opt_in_and_a_sign_in_never() {
        let (rt, run, cards) = answering(Some(Answer::AllowOnce));
        rt.update_settings(|s| s.approvals.autonomy = anycu_policy::Autonomy::AskEveryStep);
        let mut chat = crate::tests::chat(&rt, &run.id);
        let app = anycu_engine::AppInfo {
            name: "No Such App".into(),
            bundle_id: "com.google.Chrome".into(),
            pid: None,
            path: None,
            running: false,
        };
        let engine = rt.engine_for(&run.id);
        let hand = window_hand(&rt, &run, &app, &app.name, &engine, &app.name);
        let button = |label| on_page("AXButton", label);
        let paste = TargetInfo {
            paste: true,
            ..on_page("AXMenuItem", "Paste")
        };
        // One question in the chat for each card; an empty one is asked on the Mac only.
        let mut asked = |target: TargetInfo, text: Option<&str>, sign_in, pays, terminal| {
            let r = authorize_to(
                &rt,
                &run,
                &app.name,
                &app.bundle_id,
                text.map_or("click", |_| "type_text"),
                Some(&target),
                text,
                None,
                None,
                None,
                Some((&hand, Some(sign_in))),
                pays,
                terminal,
            );
            assert!(r.is_ok());
            let c = chat();
            assert_eq!(c.len(), std::mem::take(&mut *cards.lock().unwrap()).len());
            assert!(!c.is_empty());
            c
        };
        let no = Terminal::No;
        for label in ["Delete account", "Next page"] {
            let c = asked(button(label), None, false, None, no);
            assert!(c[0].contains(label), "{c:?}");
        }
        let buys = Some(Pays {
            name: "Buy",
            presses: true,
        });
        let card = "4242 4242 4242 4242";
        for all in [false, true] {
            rt.update_settings(|s| {
                let rule = s.agents.rules.get_mut(&run.agent).unwrap();
                rule.answers_all_in_chat = all;
            });
            for (what, c) in [
                ("paying", asked(button("Pay now"), None, false, None, no)),
                (
                    "Return that pays",
                    asked(button("Name"), Some("a\n"), false, buys, no),
                ),
                (
                    "a card number",
                    asked(button("Name"), Some(card), false, None, no),
                ),
                (
                    "a terminal",
                    asked(button("Name"), Some("ls"), false, None, Terminal::Yes),
                ),
                ("the clipboard", asked(paste.clone(), None, false, None, no)),
            ] {
                assert!(c.iter().all(|m| m.is_empty() != all), "{what}: {c:?}");
            }
            for (what, c) in [
                ("a sign-in", asked(button("Sign in"), None, true, None, no)),
                // Its card is about the risky button, and a yes to it submits the sign-in.
                (
                    "a risky sign-in",
                    asked(button("Delete account"), None, true, None, no),
                ),
                (
                    "a sign-in that pays",
                    asked(button("Pay now"), None, true, None, no),
                ),
            ] {
                assert!(c.iter().all(String::is_empty), "{what}: {c:?}");
            }
            // A card number sent in two calls: a yes to the first half doesn't clear the record,
            // so the second half is asked about as one.
            let field = || on_page("AXTextField", "Number");
            let c = asked(field(), Some("4242 4242 "), false, None, no);
            assert!(!c[0].is_empty(), "{c:?}");
            let c = asked(field(), Some("4242 4242"), false, None, no);
            assert!(c.iter().all(|m| m.is_empty() != all), "{c:?}");
            assert!(!all || c[0].contains("a card number ending 4242"), "{c:?}");
            // That was the user's own yes on the Mac, about the number: it doesn't ask again.
            let c = asked(field(), Some(" "), false, None, no);
            assert!(!c[0].contains("card number"), "{c:?}");
        }
        // `wait_for(user=…)`.
        let kind = AskKind::HandOff {
            can_continue: false,
            asked: true,
        };
        assert!(hand.ask("wait_for", kind, "Choose a seat", "").is_err());
        assert_eq!(chat(), [""]);
    }

    /// A card number typed in two calls, in Autonomous, answered from the chat: a no leaves what
    /// was sent before on record, and a yes settles nothing.
    #[test]
    fn an_answer_from_the_chat_never_clears_what_was_sent() {
        let (rt, run, cards) = answering(None);
        rt.update_settings(|s| {
            s.approvals.autonomy = anycu_policy::Autonomy::Autonomous;
            s.approvals.timeout_seconds = 15;
        });
        let _chat = crate::tests::chat(&rt, &run.id);
        for (text, action) in [
            ("4242 4242 ", None),
            ("4242 4242", Some("decline")),
            ("4242 4242", Some("accept")),
            (".", Some("accept")),
        ] {
            let (r2, id) = (rt.clone(), run.id.clone());
            let answer = std::thread::spawn(move || {
                if let Some(action) = action {
                    crate::tests::until(|| {
                        let open = r2.pending_approvals();
                        open.iter().any(|p| r2.answer_in_chat(&id, p.id, action))
                    });
                }
            });
            let r = authorize_to(
                &rt,
                &run,
                "Google Chrome",
                "com.google.Chrome",
                "type_text",
                Some(&on_page("AXTextField", "Number")),
                Some(text),
                None,
                None,
                None,
                None,
                None,
                Terminal::No,
            );
            answer.join().unwrap();
            assert_eq!(r.is_ok(), action != Some("decline"), "{text:?}");
            let c = std::mem::take(&mut *cards.lock().unwrap());
            assert_eq!(c.len(), action.iter().len(), "{text:?}: {c:?}");
            assert!(c.iter().all(|c| c.contains("a card number")), "{c:?}");
        }
    }

    #[test]
    fn a_yes_to_files_is_none_to_paying() {
        let effect = Effect {
            kind: EffectKind::Share,
            items: vec!["/tmp/a.pdf".into()],
            dest: Some("shop.example".into()),
            cross_volume: false,
            src_volume: None,
            dest_volume: None,
            from_clipboard: false,
            already_there: vec![],
        };
        let field = on_page("AXTextField", "Name");
        let c = paying_cards(
            "press_key",
            field,
            None,
            Some(effect),
            Some("Place order"),
            Terminal::No,
        );
        assert_eq!(c.len(), 2, "{c:?}");
        assert!(c[0].contains("to shop.example"), "{c:?}");
        assert!(c[1].starts_with(ORDER), "{c:?}");
    }

    #[test]
    fn a_yes_to_the_clipboard_is_none_to_paying() {
        let mut item = on_page("AXMenuItem", "Paste and pay now");
        item.paste = true;
        let c = paying_cards("click", item, None, None, None, Terminal::No);
        assert_eq!(c.len(), 2, "{c:?}");
        assert!(c[0].contains("paste your clipboard"), "{c:?}");
        assert!(c[1].contains("click \"Paste and pay now\""), "{c:?}");
    }

    /// Paying is the question in a sign-in form too; the sign-in card never stands in for it.
    #[test]
    fn a_sign_in_form_that_pays_asks_about_paying() {
        let field = on_page("AXTextField", "Email");
        let c = paying_cards(
            "press_key",
            field,
            None,
            None,
            Some("Place order"),
            Terminal::No,
        );
        assert!(c.len() == 1 && c[0].starts_with(ORDER), "{c:?}");
        let c = paying_cards(
            "click",
            on_page("AXButton", "Pay now"),
            None,
            None,
            None,
            Terminal::No,
        );
        assert!(c.len() == 1 && c[0].contains("click \"Pay now\""), "{c:?}");
    }

    fn ask(rt: &Runtime, run: &RunInfo, can_continue: bool) -> Result<(), Stop> {
        let app = anycu_engine::AppInfo {
            name: "No Such App".into(),
            bundle_id: "example.no-such-app".into(),
            pid: None,
            path: None,
            running: false,
        };
        let engine = rt.engine_for(&run.id);
        window_hand(rt, run, &app, "No Such App", &engine, "example.no-such-app").ask(
            "click",
            AskKind::HandOff {
                can_continue,
                asked: false,
            },
            "Codex needs you to sign in",
            "AnyCU never types passwords.",
        )
    }

    #[test]
    fn after_show_page_the_card_names_only_its_buttons() {
        let never = "github.com in Google Chrome. AnyCU never types passwords.";
        let through = "\nConnected through /x.";
        let goes_on = " \"Let it continue\" clicks \"Sign in. Now\".";
        assert_eq!(
            after_show(&format!("{never}{goes_on}{through}")),
            format!("{never}{through}")
        );
        assert_eq!(after_show(&format!("{never}{goes_on}")), never);
        for same in [never, "github.com in Google Chrome.", ""] {
            assert_eq!(after_show(same), same);
        }
    }

    #[test]
    fn each_answer_to_a_hand_off() {
        // "Let it continue" (also a test's allow_once) lets one action through; the next asks.
        let (rt, run, cards) = answering(Some(Answer::AllowOnce));
        assert!(ask(&rt, &run, true).is_ok());
        assert!(ask(&rt, &run, true).is_ok());
        assert_eq!(
            *cards.lock().unwrap(),
            ["Codex needs you to sign in | No Such App. AnyCU never types passwords."; 2]
        );
        // With nothing to continue it means the user is done.
        let done = "The user was handed the sign-in and says they are done.";
        assert!(matches!(ask(&rt, &run, false), Err(Stop::Done(t)) if t == done));
        let (rt, run, _) = answering(Some(Answer::Done));
        assert!(matches!(ask(&rt, &run, true), Err(Stop::Done(t)) if t == done));
        let (rt, run, _) = answering(Some(Answer::Deny));
        assert!(matches!(ask(&rt, &run, true), Err(Stop::No(t))
            if t.starts_with("The user didn't sign in (declined). Nothing was done.")));
        // Nobody there to ask: declined.
        rt.set_listener(None);
        assert!(matches!(ask(&rt, &run, true), Err(Stop::No(_))));
    }

    #[test]
    fn a_card_closes_when_the_agent_gives_up() {
        let (rt, run, _) = answering(None);
        rt.call_arrived("a:1");
        rt.set_meta(&run.id, "op", "a:1");
        let r2 = rt.clone();
        let cancel = std::thread::spawn(move || {
            let card = loop {
                match r2.pending_approvals().first() {
                    Some(c) => break c.id,
                    None => std::thread::sleep(Duration::from_millis(5)),
                }
            };
            // Another call, or one nobody knows: the card stays.
            r2.cancel_call("b:1");
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(r2.pending_approvals().len(), 1);
            r2.cancel_call("a:1");
            card
        });
        assert!(matches!(ask(&rt, &run, true), Err(Stop::No(t))
            if t.contains("(the agent stopped waiting). Nothing was done.")));
        assert!(!rt.answer(cancel.join().unwrap(), Answer::AllowOnce));
        // Every other card of that call too, and its next input.
        let refused = authorize(
            &rt,
            &run,
            "Notes",
            "com.apple.Notes",
            "click",
            Some(&TargetInfo {
                app: "Notes".into(),
                bundle_id: "com.apple.Notes".into(),
                index: None,
                role: "AXButton".into(),
                label: "Delete account".into(),
                secure: false,
                effect: None,
                in_web: false,
                paste: false,
                document: None,
            }),
            None,
            None,
            None,
        );
        let why = "The agent stopped waiting. Nothing was done.";
        assert_eq!(refused, Err(why.to_string()));
        assert_eq!(rt.gate(&run.id), Err(crate::GAVE_UP.to_string()));
        assert!(rt.lease(&run.id, (1, 1)).is_err());
        let log = rt.activity(1, 10);
        let said = |e: &&crate::journal::Entry| e.summary.ends_with(why);
        assert_eq!(log.iter().filter(said).count(), 2);
        // The agent's next call is not affected.
        rt.call_ended("a:1");
        assert!(rt.gate(&run.id).is_ok());
    }

    #[test]
    fn done_approves_nothing_on_another_card_and_a_hand_off_can_end_by_itself() {
        let (rt, run, _) = answering(Some(Answer::Done));
        assert_eq!(
            rt.ask(
                &run,
                "Notes",
                "com.apple.Notes",
                AskKind::Risky { critical: None },
                "t",
                "d",
                false
            )
            .0,
            Answer::Deny
        );
        let (rt, run, _) = answering(None);
        let kind = AskKind::HandOff {
            can_continue: true,
            asked: false,
        };
        let (ended, front) = rt.ask_card(
            &run,
            "Notes",
            "com.apple.Notes",
            kind,
            "t",
            "d",
            false,
            Some(Shows::Window(0, 0)),
            &mut || true,
        );
        assert_eq!((ended, front), (Ended::Over, None));
        assert!(rt.pending_approvals().is_empty());
        // A card that isn't there, or isn't a hand-off, shows nothing.
        assert!(!rt.show_approval(1));
    }
}
