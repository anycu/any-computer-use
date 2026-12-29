//! Who may use AnyCU: a program without a rule (`agents.rules`) is new. With
//! `agents.new_agents = ask` its first call shows one card and waits; both answers become the
//! agent's rule, so it is asked once. An answer about a program that can't be identified counts for
//! its connection only: a rule would let in every other such program. Connecting an agent in AnyCU
//! makes the rule of one whose maker is known (`connected`).

use crate::agents::{known_signer, session_names};
use crate::{Answer, AskKind, Ended, GAVE_UP, RunState, Runtime, Settings, tasks};
use anycu_policy::{AgentRule, NewAgents};
use std::time::Duration;

fn rule_of<'a>(s: &'a Settings, name: &str) -> Option<(&'a String, &'a AgentRule)> {
    let mut rules = s.agents.rules.iter();
    rules.find(|(k, _)| k.eq_ignore_ascii_case(name))
}

/// The program a rule is for: the one it is bound to, else the known maker of the agent it names.
/// None: a rule bound to nobody (from before connecting named the maker), which lets in nobody
/// until the user is asked. An empty identity (stored by an earlier version) binds nobody.
fn owner<'a>(name: &str, r: &'a AgentRule) -> Option<&'a str> {
    let bound = r.identity.as_deref().filter(|i| !i.is_empty());
    bound.or_else(|| known_signer(name))
}

/// The rule that decides about an agent. One that is turned off does so whoever it is bound to;
/// one that is turned on only when it is for some program.
fn deciding<'a>(s: &'a Settings, name: &str) -> Option<(&'a String, &'a AgentRule)> {
    rule_of(s, name).filter(|(k, r)| !r.enabled || owner(k, r).is_some())
}

impl Runtime {
    /// The name a program goes by: the one it reports, unless another program has it (by its
    /// rule, or by a connection still waiting for the user's answer).
    pub(crate) fn name_for(&self, agent: &str, identity: &str) -> String {
        let s = self.settings();
        let st = self.inner.state.lock().unwrap();
        let taken = |name: &str| match deciding(&s, name).map(|(k, r)| owner(k, r)) {
            // Turned off and bound to nobody: every program that uses the name meets it.
            Some(None) => false,
            // A program that can't be identified is not the known one either.
            Some(Some(known)) => known != identity,
            // (Nor is it the same as another one that can't be identified.)
            None => st.runs.values().any(|r| {
                r.info.agent.eq_ignore_ascii_case(name)
                    && (identity.is_empty() || r.identity != identity)
            }),
        };
        let mut name = agent.to_string();
        let mut n = 1;
        while taken(&name) {
            name = match n {
                1 => format!("{agent} (other program)"),
                _ => format!("{agent} (other program {n})"),
            };
            n += 1;
        }
        name
    }

    /// A program connected: records it as new when nothing is to be asked, or notes it on its
    /// rule. (`admit` decides about one that can't be identified.)
    pub(crate) fn note_agent(&self, name: &str, identity: &str, program: &str) {
        let s = self.settings();
        let Some((key, rule)) = deciding(&s, name) else {
            let new = s.agents.new_agents;
            // A program the user turned off stays off under a new name, without a question.
            if new != NewAgents::Ask || turned_off(&s, identity) {
                self.set_rule(name, identity, program, new == NewAgents::Allow);
            }
            return;
        };
        if owner(key, rule) != Some(identity) {
            return;
        }
        if rule.identity.as_deref() != Some(identity) {
            // Its known maker's first connection.
            self.set_rule(name, identity, program, true);
        } else if !program.is_empty() && rule.program != program {
            let key = key.clone();
            self.update_settings(|s| {
                if let Some(r) = s.agents.rules.get_mut(&key) {
                    r.program = program.to_string();
                }
            });
        }
    }

    /// Makes the agent's rule, or binds the one it has that is bound to nobody (its limit stays).
    /// Never turned on for a program that is turned off under another name, nor when the rule is
    /// turned off already; never made for a program that can't be identified. Nor may its chat
    /// answer when the user turned that off for the program under another name, nor that of a new
    /// rule for a user who confirms every loosening: they turn it on themselves.
    pub(crate) fn set_rule(&self, name: &str, identity: &str, program: &str, on: bool) {
        let bound = |r: &AgentRule| r.identity.as_deref().is_some_and(|i| !i.is_empty());
        if identity.is_empty() || rule_of(&self.settings(), name).is_some_and(|(_, r)| bound(r)) {
            return;
        }
        self.update_settings(|s| {
            let on = on && !turned_off(s, identity);
            let key = rule_of(s, name).map_or(name.to_string(), |(k, _)| k.clone());
            let chat = !has_rule(s, identity, |r| !r.answers_in_chat)
                && (s.agents.rules.contains_key(&key) || !s.approvals.require_auth_to_loosen);
            let r = s.agents.rules.entry(key).or_default();
            r.enabled &= on;
            r.answers_in_chat &= chat;
            r.identity = Some(identity.to_string());
            r.program = program.to_string();
        });
    }

    /// The user connected an agent. The click is the answer for the program of a maker AnyCU
    /// knows; any other agent asks at its first call, which shows the user the program: a name
    /// alone is anyone's. (An agent that has a rule keeps it, turned off too.) Returns what the
    /// user should know: an agent that can't be used yet, and why.
    pub(crate) fn connected(&self, agent: &str, mcp_path: &str) -> Vec<String> {
        let mut notes = vec![];
        for name in session_names(agent, mcp_path) {
            let had = rule_of(&self.settings(), &name).is_some();
            let signer = known_signer(&name);
            if let Some(signer) = signer {
                self.set_rule(&name, signer, "", true);
            }
            let s = self.settings();
            let on_it = "You can turn it on in Settings → Agents.";
            match rule_of(&s, &name) {
                Some((_, r)) if r.enabled => {}
                Some(_) if had => notes.push(format!("{name} is still turned off. {on_it}")),
                Some((key, _)) => {
                    let other = s.agents.rules.iter().find(|(k, r)| {
                        *k != key && !r.enabled && owner(k, r) == signer
                    });
                    let other = other.map_or("another agent", |(k, _)| k);
                    notes.push(format!(
                        "{name} starts turned off, because {other}, from the same maker, is turned off. {on_it}"
                    ));
                }
                None if s.agents.new_agents == NewAgents::Refuse => notes.push(format!(
                    "AnyCU refuses new programs now, so it will refuse {name}. You can change that in Settings → Agents, under \"A new program\"."
                )),
                None => {}
            }
        }
        notes
    }

    /// Before a call reads or does anything: may this program use AnyCU at all? Asks the user
    /// about a new one and waits. Err: what the agent is told.
    pub(crate) fn admit(&self, run_id: &str, tool: &str) -> Result<(), String> {
        loop {
            self.gate(run_id)?;
            let (run, identity, answer) = {
                let st = self.inner.state.lock().unwrap();
                let r = st.runs.get(run_id).ok_or("This session has ended.")?;
                (r.info.clone(), r.identity.clone(), r.allowed)
            };
            let agent = &run.agent;
            // Its rule was made or removed while it was connected.
            let unbound = |r: &AgentRule| r.identity.as_deref().is_none_or(str::is_empty);
            if rule_of(&self.settings(), agent).is_none_or(|(_, r)| unbound(r)) {
                self.note_agent(agent, &identity, &run.program);
            }
            if let Some((key, rule)) = deciding(&self.settings(), agent) {
                if owner(key, rule).is_some_and(|o| o != identity) {
                    return Err(format!(
                        "Another program uses the name {agent} in AnyCU. Nothing was done. Ask the user to restart this agent."
                    ));
                }
                if !rule.enabled {
                    return Err(format!(
                        "{agent} is turned off in AnyCU → Settings → Agents. Nothing was done. Don't try another way; only the user can turn it on."
                    ));
                }
                return Ok(());
            }
            if identity.is_empty() {
                match (answer, self.settings().agents.new_agents) {
                    (Some(true), _) | (None, NewAgents::Allow) => return Ok(()),
                    (Some(false), _) => return Err(not_allowed(agent)),
                    (None, NewAgents::Refuse) => {
                        return Err(format!(
                            "AnyCU is set to refuse new programs, and it can't tell which program {agent} is. Nothing was done. Only the user can change that, in AnyCU → Settings → Agents."
                        ));
                    }
                    (None, NewAgents::Ask) => {}
                }
            }
            // One card for each program, however many of its connections call.
            {
                let mut st = self.inner.state.lock().unwrap();
                if !st.asking.insert(agent.clone()) {
                    let wait = Duration::from_millis(250);
                    drop(self.inner.cv.wait_timeout(st, wait).unwrap());
                    continue;
                }
            }
            let asked = self.ask_new(&run, &identity, tool);
            self.inner.state.lock().unwrap().asking.remove(agent);
            self.inner.cv.notify_all();
            asked?;
        }
    }

    /// Keeps the user's answer: as the agent's rule, or, for a program that can't be identified,
    /// on its connection.
    fn keep(&self, run: &crate::RunInfo, identity: &str, on: bool) {
        if !identity.is_empty() {
            return self.set_rule(&run.agent, identity, &run.program, on);
        }
        if let Some(r) = self.inner.state.lock().unwrap().runs.get_mut(&run.id) {
            r.allowed = Some(on);
        }
    }

    /// The card. Ok: allowed, and the answer is kept (`keep`).
    fn ask_new(&self, run: &crate::RunInfo, identity: &str, tool: &str) -> Result<(), String> {
        let agent = &run.agent;
        let title = format!("Let {agent} use AnyCU?");
        let log = |what: &str, decision: &str| {
            let summary = format!("{title} {what}");
            self.log(
                &run.id,
                agent,
                "AnyCU",
                tool,
                summary.trim_end(),
                decision,
                None,
            );
        };
        if !self.has_listener() {
            log("The app is not open to ask.", "refused");
            return Err(format!(
                "{agent} is new to AnyCU, and AnyCU's app is not open to ask the user about it. Nothing was done. Ask the user to open AnyCU."
            ));
        }
        let (ended, _) = self.ask_card(
            run,
            "AnyCU",
            anycu_protocol::BUNDLE_ID,
            AskKind::NewAgent,
            &title,
            &detail(&run.program, identity),
            false,
            None,
            &mut || false,
        );
        match ended {
            Ended::Answer(Answer::AllowOnce | Answer::AllowAlways) => {
                self.keep(run, identity, true);
                let once = identity.is_empty();
                log(
                    "",
                    if once {
                        "approved once"
                    } else {
                        "approved always"
                    },
                );
                Ok(())
            }
            Ended::GaveUp => {
                log(&format!("{GAVE_UP} Nothing was done."), "declined");
                Err(GAVE_UP.into())
            }
            // Stop and a closed connection end the card too: no answer about the program.
            Ended::Answer(Answer::Deny) if self.still_there(&run.id) => {
                self.keep(run, identity, false);
                log("", "declined");
                Err(if identity.is_empty() {
                    not_allowed(agent)
                } else {
                    format!(
                        "The user did not allow {agent} to use AnyCU. Nothing was done. Don't try another way; the user can turn it on in AnyCU → Settings → Agents."
                    )
                })
            }
            _ => {
                log("No answer.", "declined");
                Err(format!(
                    "{agent} is new to AnyCU, and the user has not said yet whether it may use it. Nothing was done. Tell the user; the next call asks again."
                ))
            }
        }
    }

    fn still_there(&self, run: &str) -> bool {
        let st = self.inner.state.lock().unwrap();
        st.runs.get(run).is_some_and(|r| {
            r.info.state != RunState::Stopped && !tasks::process_stopped(&st, r.program_pid)
        })
    }
}

/// Whether an agent's name says enough on a card: a rule binds it to a signer Apple vouches for.
pub(crate) fn vouched(agent: &str, identity: &str) -> bool {
    (identity.starts_with("team:") || identity.starts_with("apple:"))
        && !agent.contains("(other program")
}

/// What is known of the program, for a card.
pub(crate) fn who(program: &str) -> String {
    match program {
        "" => "AnyCU can't tell which program this is.".into(),
        p => format!("Connected through {p}."),
    }
}

/// The card's text: what is known of the program (as `RunInfo.program` has it), what is asked, and
/// how long the answer counts.
/// (Settings → Agents says the same of a program that can't be identified.)
fn detail(program: &str, identity: &str) -> String {
    let who = who(program);
    let how_long = match identity {
        "" => "You will be asked again the next time it connects.",
        _ => "You are asked once.",
    };
    format!("{who}\n\nIt is new to AnyCU. It would work in your apps under your rules. {how_long}")
}

/// For a program that can't be identified, which has no rule the user could turn on.
fn not_allowed(agent: &str) -> String {
    format!(
        "The user did not allow {agent} to use AnyCU. Nothing was done. Don't try another way; AnyCU asks the user again when {agent} next connects."
    )
}

fn turned_off(s: &Settings, identity: &str) -> bool {
    has_rule(s, identity, |r| !r.enabled)
}

/// Whether a rule of this program, under any name, is one that `is`.
fn has_rule(s: &Settings, identity: &str, is: fn(&AgentRule) -> bool) -> bool {
    let mut rules = s.agents.rules.iter();
    !identity.is_empty() && rules.any(|(k, r)| is(r) && owner(k, r) == Some(identity))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Event;
    use anycu_policy::Tier;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::thread;

    fn rt(tag: &str) -> (Runtime, PathBuf) {
        let dir = std::env::temp_dir().join(format!("us-new-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (Runtime::new_unsigned(&dir), dir)
    }

    /// Answers every card (None: leaves it open) and keeps their titles and details.
    fn answering(rt: &Runtime, answer: Option<Answer>) -> Arc<Mutex<Vec<(String, String)>>> {
        let seen = Arc::new(Mutex::new(vec![]));
        let (r2, s2) = (rt.clone(), seen.clone());
        rt.set_listener(Some(Arc::new(move |e: &Event| {
            if let Event::Approval { approval: a } = e {
                s2.lock().unwrap().push((a.title.clone(), a.detail.clone()));
                if let Some(answer) = answer {
                    let (r3, id) = (r2.clone(), a.id);
                    thread::spawn(move || r3.answer(id, answer));
                }
            }
        })));
        seen
    }

    fn list(rt: &Runtime, run: &str) -> (String, bool) {
        let (c, is_error) = rt.call_tool(run, "list_apps", &json!({}));
        let anycu_protocol::Content::Text { text } = &c[0] else {
            panic!("text")
        };
        (text.clone(), is_error)
    }

    #[test]
    fn the_card_says_what_is_known_of_the_program() {
        let (rt, dir) = rt("card");
        let seen = answering(&rt, Some(Answer::Deny));
        for program in ["", "/opt/amp (not signed by a developer)"] {
            let run = rt.start_run_from("Amp", "x", program, program);
            assert!(list(&rt, &run).1);
        }
        let asks = "\n\nIt is new to AnyCU. It would work in your apps under your rules.";
        let again = "You will be asked again the next time it connects.";
        let details: Vec<_> = seen.lock().unwrap().iter().map(|c| c.1.clone()).collect();
        assert_eq!(
            details,
            [
                format!("AnyCU can't tell which program this is.{asks} {again}"),
                format!(
                    "Connected through /opt/amp (not signed by a developer).{asks} You are asked once."
                ),
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_program_asks_once() {
        let (rt, dir) = rt("once");
        let start = |name: &str, id: &str| rt.start_run_from(name, "x", "~/bin/x (not signed)", id);
        let rule = |name: &str| rt.settings().agents.rules.get(name).cloned();

        // The app isn't there to ask: refused, and nothing is remembered.
        let amp = start("Amp", "path:/amp");
        assert!(rule("Amp").is_none(), "connecting makes no rule");
        assert!(list(&rt, &amp).1 && rule("Amp").is_none());

        // Allowed: every call waits for the card, list_apps too, and it comes once, also for
        // two connections at the same time.
        let seen = answering(&rt, Some(Answer::AllowOnce));
        let two = start("Amp", "path:/amp");
        thread::scope(|s| {
            s.spawn(|| assert!(!list(&rt, &amp).1));
            s.spawn(|| assert!(!list(&rt, &two).1));
        });
        assert!(!list(&rt, &start("Amp", "path:/amp")).1);
        assert_eq!(
            *seen.lock().unwrap(),
            [(
                "Let Amp use AnyCU?".to_string(),
                "Connected through ~/bin/x (not signed).\n\nIt is new to AnyCU. It would work in your apps under your rules. You are asked once.".to_string()
            )]
        );
        let r = rule("Amp").unwrap();
        assert!(r.enabled && r.identity.as_deref() == Some("path:/amp"));

        // Not allowed: turned off, and never asked again, under another name neither.
        let seen = answering(&rt, Some(Answer::Deny));
        let bad = start("Bad", "path:/bad");
        assert!(list(&rt, &bad).0.contains("did not allow Bad"));
        assert!(!rule("Bad").unwrap().enabled);
        assert!(list(&rt, &bad).0.contains("turned off"));
        assert!(list(&rt, &start("Good", "path:/bad")).1);
        assert_eq!(seen.lock().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_an_answer_the_next_call_asks_again() {
        let (rt, dir) = rt("again");
        let run = rt.start_run_from("Amp", "x", "", "path:/amp");
        // (Past `sanitized`, which keeps the time at 15 s or more; so after the connection, which
        // saves the settings.)
        rt.inner.settings.write().unwrap().approvals.timeout_seconds = 0;
        let seen = answering(&rt, None);
        for asked in 1..=2 {
            assert!(list(&rt, &run).0.contains("asks again"));
            assert_eq!(seen.lock().unwrap().len(), asked);
        }
        // Stopping the agent while its card is open is no answer about the program either.
        rt.inner.settings.write().unwrap().approvals.timeout_seconds = 60;
        let r2 = rt.clone();
        rt.set_listener(Some(Arc::new(move |e: &Event| {
            if let Event::Approval { approval } = e {
                let (r3, run) = (r2.clone(), approval.run.clone());
                thread::spawn(move || r3.stop_run(&run));
            }
        })));
        assert!(list(&rt, &run).1);
        // Nor is an agent that stops waiting: it is told so.
        let run = rt.start_run_from("Amp", "x", "", "path:/amp");
        rt.call_arrived("op");
        let r2 = rt.clone();
        rt.set_listener(Some(Arc::new(move |e: &Event| {
            if let Event::Approval { approval } = e {
                let (r3, run) = (r2.clone(), approval.run.clone());
                thread::spawn(move || {
                    let mut st = r3.inner.state.lock().unwrap();
                    let meta = &mut st.runs.get_mut(&run).unwrap().meta;
                    meta.insert("op".into(), "op".into());
                    drop(st);
                    r3.cancel_call("op");
                });
            }
        })));
        assert_eq!(list(&rt, &run), (GAVE_UP.to_string(), true));
        assert!(rt.settings().agents.rules.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_program_never_uses_the_answer_given_to_another() {
        let (rt, dir) = rt("names");
        let name = |r: &str| rt.run_info(r).unwrap().agent;
        // Both connect before either is answered.
        let a = rt.start_run_from("Amp", "x", "", "path:/a");
        let b = rt.start_run_from("Amp", "x", "", "path:/b");
        assert_eq!(name(&b), "Amp (other program)");
        answering(&rt, Some(Answer::AllowOnce));
        assert!(!list(&rt, &a).1 && !list(&rt, &b).1);
        let seen = answering(&rt, Some(Answer::Deny));
        let c = rt.start_run_from("Amp", "x", "", "path:/c");
        assert_eq!(name(&c), "Amp (other program 2)");
        assert!(list(&rt, &c).1);
        assert_eq!(seen.lock().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Finding 2: an answer about a program nobody can name is for its connection only.
    #[test]
    fn an_answer_for_an_unidentified_program_is_not_kept() {
        let (rt, dir) = rt("unidentified");
        let start = || rt.start_run_from("Amp", "x", "", "");
        let seen = answering(&rt, Some(Answer::AllowOnce));
        let a = start();
        assert!(!list(&rt, &a).1 && !list(&rt, &a).1);
        assert_eq!(seen.lock().unwrap().len(), 1, "once for one connection");
        assert!(rt.settings().agents.rules.is_empty(), "nothing is stored");
        // The next one asks for itself, while the first is open and after it has gone.
        let b = start();
        assert!(!list(&rt, &b).1);
        rt.end_run(&a);
        rt.end_run(&b);
        assert!(!list(&rt, &start()).1);
        assert_eq!(seen.lock().unwrap().len(), 3);
        // Not allowed: that connection stays refused, without another card.
        let seen = answering(&rt, Some(Answer::Deny));
        let c = start();
        for _ in 0..2 {
            assert!(list(&rt, &c).0.contains("did not allow Amp"));
        }
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(rt.settings().agents.rules.is_empty());
        // An empty identity stored by an earlier version matches nobody.
        rt.end_run(&c);
        rt.update_settings(|s| {
            let r = AgentRule {
                identity: Some(String::new()),
                ..Default::default()
            };
            s.agents.rules.insert("Old".into(), r);
        });
        assert!(list(&rt, &rt.start_run_from("Old", "x", "", "")).1);
        assert_eq!(seen.lock().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const ANTHROPIC: &str = "team:Q6L2SF6YDW";

    /// Finding 1: whoever comes first under a connected agent's name gets nothing by it.
    #[test]
    fn connecting_an_agent_lets_in_only_its_maker() {
        let (rt, dir) = rt("maker");
        let start = |name: &str, id: &str| rt.start_run_from(name, "x", "~/bin/x", id);
        let name = |r: &str| rt.run_info(r).unwrap().agent;
        let seen = answering(&rt, Some(Answer::Deny));
        let cards = || seen.lock().unwrap().len();

        // A known maker: another program that comes first is another agent, and asks; the real
        // one doesn't ask.
        rt.connected("claude-code", "");
        let fake = start("Claude Code", "path:/fake");
        assert_eq!(name(&fake), "Claude Code (other program)");
        assert!(list(&rt, &fake).1 && cards() == 1);
        assert!(list(&rt, &start("Claude Code", "")).1 && cards() == 2);
        let real = start("Claude Code", ANTHROPIC);
        assert_eq!(name(&real), "Claude Code");
        assert!(!list(&rt, &real).1 && cards() == 2);

        // No known maker: no rule by connecting; the first program asks.
        rt.connected("cursor", "");
        assert!(!rt.settings().agents.rules.contains_key("Cursor"));
        assert!(list(&rt, &start("Cursor", "path:/fake2")).1 && cards() == 3);

        // Connecting turns nothing on for a program the user turned off.
        rt.update_settings(|s| s.agents.rules.get_mut("Claude Code").unwrap().enabled = false);
        rt.connected("claude-desktop", "");
        assert!(
            list(&rt, &start("Claude", ANTHROPIC))
                .0
                .contains("turned off")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_card_names_the_program_only_when_no_signer_vouches_for_it() {
        let (rt, dir) = rt("vouched");
        let seen = answering(&rt, Some(Answer::Deny));
        let detail = |name: &str, id: &str, program: &str, text: &str| {
            let run = rt
                .run_info(&rt.start_run_from(name, "x", program, id))
                .unwrap();
            rt.ask(
                &run,
                "Notes",
                "com.apple.Notes",
                AskKind::Step,
                "t",
                text,
                false,
            );
            seen.lock().unwrap().pop().unwrap().1
        };
        rt.connected("claude-code", "");
        assert_eq!(detail("Claude Code", ANTHROPIC, "~/claude", "Why."), "Why.");
        assert_eq!(
            detail("Claude Code", "team:X", "~/x", ""),
            "Connected through ~/x."
        );
        assert_eq!(
            detail("Script", "path:/x", "/x", "Why."),
            "Why.\nConnected through /x."
        );
        assert_eq!(
            detail("Agent", "", "", "Why."),
            "Why.\nAnyCU can't tell which program this is."
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn connecting_says_when_the_agent_cant_be_used_yet() {
        let (rt, dir) = rt("notes");
        assert!(rt.connected("cursor", "").is_empty() && rt.connected("codex", "").is_empty());
        rt.update_settings(|s| {
            s.agents.new_agents = NewAgents::Refuse;
            let off = AgentRule {
                enabled: false,
                identity: Some(ANTHROPIC.into()),
                ..Default::default()
            };
            // (Turned off too, but of another maker.)
            let other = AgentRule {
                identity: Some("team:X".into()),
                ..off.clone()
            };
            s.agents.rules.insert("Amp".into(), other);
            s.agents.rules.insert("Claude".into(), off);
        });
        let note = |agent: &str| rt.connected(agent, "").join(" ");
        assert!(
            note("codex").is_empty(),
            "its maker is known: nothing is refused"
        );
        assert!(
            note("cursor").starts_with("AnyCU refuses new programs now, so it will refuse Cursor.")
        );
        assert!(
            note("claude-code").starts_with("Claude Code starts turned off, because Claude, from")
        );
        assert!(note("claude-code").starts_with("Claude Code is still turned off."));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Without the question a rule is made when the program connects, on or off as the user chose.
    #[test]
    fn allow_and_refuse_decide_when_a_program_connects() {
        for (new, on) in [(NewAgents::Allow, true), (NewAgents::Refuse, false)] {
            let (rt, dir) = rt(&format!("unasked-{on}"));
            rt.update_settings(|s| s.agents.new_agents = new);
            let seen = answering(&rt, None);
            let run = rt.start_run_from("Amp", "x", "/amp", "path:/amp");
            let rule = rt.settings().agents.rules["Amp"].clone();
            assert_eq!(
                (rule.enabled, rule.identity.as_deref()),
                (on, Some("path:/amp"))
            );
            assert_eq!(list(&rt, &run).1, !on);
            // One that can't be identified gets the same answer and no rule.
            let run = rt.start_run_from("Script", "x", "", "");
            assert_eq!(list(&rt, &run).1, !on);
            assert_eq!(rt.settings().agents.rules.len(), 1);
            assert!(seen.lock().unwrap().is_empty(), "nobody is asked");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_new_name_gives_a_program_no_answers_in_chat_back() {
        let (rt, dir) = rt("no-chat");
        rt.update_settings(|s| s.agents.new_agents = NewAgents::Allow);
        rt.start_run_from("Amp", "x", "/amp", "path:/amp");
        rt.update_settings(|s| s.agents.rules.get_mut("Amp").unwrap().answers_in_chat = false);
        rt.start_run_from("Renamed", "x", "/amp", "path:/amp");
        rt.start_run_from("Other", "x", "/other", "path:/other");
        let rules = rt.settings().agents.rules;
        assert!(rules["Renamed"].enabled && !rules["Renamed"].answers_in_chat);
        assert!(rules["Other"].answers_in_chat);
        // A user who confirms every loosening turns it on themselves, for each new agent.
        rt.update_settings(|s| s.approvals.require_auth_to_loosen = true);
        rt.start_run_from("Late", "x", "/late", "path:/late");
        let rules = rt.settings().agents.rules;
        assert!(rules["Late"].enabled && !rules["Late"].answers_in_chat);
        assert!(rules["Other"].answers_in_chat, "an agent they had keeps it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rule_stays_with_its_program() {
        let (rt, dir) = rt("stays");
        rt.update_settings(|s| s.agents.new_agents = NewAgents::Allow);
        let program = || {
            let r = &rt.settings().agents.rules["Claude Code"];
            (r.identity.clone().unwrap(), r.program.clone())
        };
        let start = |id: &str, program: &str| rt.start_run_from("Claude Code", "x", program, id);
        let mine = "path:/mine".to_string();
        rt.update_settings(|s| {
            let r = AgentRule {
                identity: Some(mine.clone()),
                ..Default::default()
            };
            s.agents.rules.insert("Claude Code".into(), r);
        });
        // What is said of the program follows it, and isn't lost when nothing is known.
        for (says, kept) in [
            ("/mine 1", "/mine 1"),
            ("/mine 2", "/mine 2"),
            ("", "/mine 2"),
        ] {
            start(&mine, says);
            assert_eq!(program(), (mine.clone(), kept.into()));
        }
        // Another program under the name, or connecting the agent in AnyCU, doesn't take it over.
        start("path:/other", "/other");
        rt.connected("claude-code", "");
        assert_eq!(program(), (mine, "/mine 2".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Seen 2026-12-24: rules made for the bridge itself, which an update had
    /// replaced while it ran, left the real Claude Code a third agent with a card.
    #[test]
    fn rules_made_for_a_replaced_bridge_dont_shut_out_the_agent() {
        for (version, agent, asked) in [
            (8, "Claude Code (other program 2)", 1),
            (7, "Claude Code", 0),
        ] {
            let (rt, dir) = rt(&format!("bridge-{version}"));
            drop(rt);
            std::fs::create_dir_all(&dir).unwrap();
            let file = json!({"version": version, "agents": {"rules": {
                "Claude Code": {"identity": "path:/Applications/Understudy.app/Contents/MacOS/understudy-mcp"},
                "Claude Code (other program)": {"identity": "path:/Applications/AnyCU.app/Contents/MacOS/anycu-mcp"},
            }}});
            std::fs::write(dir.join("settings.json"), file.to_string()).unwrap();
            let rt = Runtime::new_unsigned(&dir);
            let seen = answering(&rt, Some(Answer::AllowOnce));
            let run = rt.start_run_from("Claude Code", "x", "~/claude (signed)", ANTHROPIC);
            assert_eq!(rt.run_info(&run).unwrap().agent, agent);
            assert!(!list(&rt, &run).1);
            assert_eq!(seen.lock().unwrap().len(), asked);
            if version == 7 {
                let fake = rt.start_run_from("Claude Code", "x", "/x", "path:/x");
                assert_eq!(
                    rt.run_info(&fake).unwrap().agent,
                    "Claude Code (other program)"
                );
                assert!(!list(&rt, &fake).1);
                assert_eq!(seen.lock().unwrap().len(), 1);
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Rules bound to nobody, in settings from before connecting named the maker.
    #[test]
    fn an_old_rule_bound_to_nobody_lets_in_nobody_unasked() {
        let (rt, dir) = rt("old");
        let start = |name: &str, id: &str| rt.start_run_from(name, "x", "~/bin/x", id);
        let name = |r: &str| rt.run_info(r).unwrap().agent;
        let rule = |name: &str| rt.settings().agents.rules[name].clone();
        rt.update_settings(|s| {
            for (name, enabled) in [("Claude Code", true), ("Cursor", true), ("Zed", false)] {
                let r = AgentRule {
                    enabled,
                    max_tier: Tier::See,
                    ..Default::default()
                };
                s.agents.rules.insert(name.into(), r);
            }
        });
        let seen = answering(&rt, Some(Answer::AllowOnce));
        let cards = || seen.lock().unwrap().len();

        assert_eq!(
            name(&start("Claude Code", "path:/fake")),
            "Claude Code (other program)"
        );
        assert!(!list(&rt, &start("Claude Code", ANTHROPIC)).1 && cards() == 0);
        assert_eq!(rule("Claude Code").identity.as_deref(), Some(ANTHROPIC));

        // Two programs at once: each is asked about, and the rule keeps its limit.
        let (a, b) = (start("Cursor", "path:/a"), start("Cursor", "path:/b"));
        assert_eq!(name(&b), "Cursor (other program)");
        assert!(
            rule("Cursor").identity.is_none(),
            "connecting binds nothing"
        );
        assert!(!list(&rt, &a).1 && !list(&rt, &b).1 && cards() == 2);
        let r = rule("Cursor");
        assert!(r.enabled && r.max_tier == Tier::See && r.identity.as_deref() == Some("path:/a"));

        // Turned off is turned off for whoever uses the name, and binds to nobody.
        for id in ["path:/z", "path:/z2", "", ""] {
            assert!(list(&rt, &start("Zed", id)).0.contains("turned off"));
        }
        assert!(rule("Zed").identity.is_none() && cards() == 2);

        // An enabled rule never goes to a program that is turned off.
        rt.update_settings(|s| {
            s.agents.rules.get_mut("Claude Code").unwrap().enabled = false;
            s.agents.rules.insert("Claude".into(), AgentRule::default());
        });
        assert!(
            list(&rt, &start("Claude", ANTHROPIC))
                .0
                .contains("turned off")
        );
        assert!(!rule("Claude").enabled && cards() == 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
