//! Dev/test CLI for the engine. Runs inside the signed app
//! (`scripts/anycu.sh cli …`) so it holds the app's own permissions.
//!
//!   trust                         Accessibility granted?
//!   apps                          running apps (pid, bundle id, name)
//!   tree  <app> [max_nodes]       compact AX tree of the app's main window + timing
//!                                 (<app> may be "App@title" to pick one window)
//!   bench <app> [runs]            snapshot latency p50/p95 and size
//!   press <app> <index>           AXPress element
//!   set   <app> <index> <text>    set AXValue
//!   type  <app> <text>            background typing (CGEventPostToPid)
//!   key   <app> <combo>           background key combo, e.g. cmd+s
//!   click <app> <index>           background mouse click at the element's centre
//!   parity <app> <text>           type in the background while watching cursor + front app
//!   access [bundle id…]           what macOS allows now, for all apps and these ones (reads only)
//!   perm                          request Accessibility + Screen Recording
//!   shot  <app> <out.jpg>         capture the window (ScreenCaptureKit)
//!   sky                           which private SkyLight paths resolved
//!   typist <pid> <text> [ms] [--after <file>]
//!                                 type slowly into a process (tests: "the user" typing);
//!                                 --after: start once <file> exists
//!   attrs <app> <index>           every attribute: settable?, value; then the actions
//!   secureinput                   secure event input on? and the HID key-down counter
//!   bgclick <app> <index> [n]     SkyLight background click (focus-without-raise + stamped events)

use anycu_ax::{Element, Limits, Snapshot, Value};
use anycu_input as input;
use objc2_app_kit::{NSApplicationActivationPolicy, NSWorkspace};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

struct App {
    pid: i32,
    bundle: String,
    name: String,
}

fn running_apps() -> Vec<App> {
    let ws = NSWorkspace::sharedWorkspace();
    let mut out = Vec::new();
    for app in ws.runningApplications().iter() {
        if app.activationPolicy() != NSApplicationActivationPolicy::Regular {
            continue;
        }
        out.push(App {
            pid: app.processIdentifier(),
            bundle: app
                .bundleIdentifier()
                .map(|s| s.to_string())
                .unwrap_or_default(),
            name: app
                .localizedName()
                .map(|s| s.to_string())
                .unwrap_or_default(),
        });
    }
    out
}

/// By bundle id, app name, or `pid:1234` (any `@window` suffix is ignored).
fn resolve(q: &str) -> Result<App, String> {
    let q = q.split_once('@').map_or(q, |(a, _)| a);
    if let Some(pid) = q.strip_prefix("pid:").and_then(|p| p.parse::<i32>().ok()) {
        // Any process, menu bar apps included.
        return Ok(
            match objc2_app_kit::NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            {
                Some(app) => App {
                    pid,
                    bundle: app
                        .bundleIdentifier()
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    name: app
                        .localizedName()
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                },
                None => App {
                    pid,
                    bundle: String::new(),
                    name: format!("pid {pid}"),
                },
            },
        );
    }
    let ql = q.to_lowercase();
    running_apps()
        .into_iter()
        .find(|a| a.bundle.to_lowercase() == ql || a.name.to_lowercase() == ql)
        .ok_or_else(|| format!("no running app called \"{q}\" (start it first)"))
}

fn main_window(app: &Element) -> Result<Element, String> {
    app.element_attr("AXFocusedWindow")
        .or_else(|| app.element_attr("AXMainWindow"))
        .or_else(|| app.windows().into_iter().next())
        .ok_or_else(|| "the app has no window".to_string())
}

fn workspace_front_pid() -> Option<i32> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|a| a.processIdentifier())
}

/// Pid of the user's front app (window-server order).
fn focused_pid() -> Option<i32> {
    input::front_window_owner(workspace_front_pid())
}

/// `app` or `app@window title substring` (to target one window only).
fn snapshot(q: &str, max: usize) -> Result<(App, Element, Snapshot), String> {
    let (q, want) = match q.split_once('@') {
        Some((a, w)) => (a, Some(w.to_lowercase())),
        None => (q, None),
    };
    let app = resolve(q)?;
    let el = Element::application(app.pid);
    let chromium = app.bundle.to_lowercase().contains("chrome");
    if chromium && el.enable_web_accessibility(true) {
        // First request builds the tree; give Chromium a moment.
        thread::sleep(Duration::from_millis(150));
    }
    let win = match want {
        Some(w) => el
            .windows()
            .into_iter()
            .find(|win| {
                w.parse::<u32>().is_ok_and(|id| win.window_id() == Some(id))
                    || win
                        .str_attr("AXTitle")
                        .is_some_and(|t| t.to_lowercase().contains(&w))
            })
            .ok_or_else(|| format!("{} has no window titled like \"{w}\"", app.name))?,
        None => main_window(&el)?,
    };
    let prune = std::env::var_os("ANYCU_NO_PRUNE").is_none_or(|v| v.is_empty());
    let snap = Snapshot::capture(
        &win,
        Limits {
            max_nodes: max,
            prune,
            ..Limits::default()
        },
    );
    Ok((app, win, snap))
}

/// An element by index, or by exact title/description with a leading `=`
/// (e.g. `=Equals`, `=7`).
fn node<'a>(snap: &'a Snapshot, idx: &str) -> Result<&'a anycu_ax::Node, String> {
    let label = idx.strip_prefix('=');
    if label.is_none() {
        let i: u32 = idx
            .parse()
            .map_err(|_| format!("bad index {idx} (use =Label to match by label)"))?;
        return snap
            .get(i)
            .ok_or_else(|| format!("index {i} not in tree ({} nodes)", snap.nodes.len()));
    }
    let idx = label.unwrap_or(idx);
    snap.nodes
        .iter()
        .find(|n| n.title.as_deref() == Some(idx) || n.description.as_deref() == Some(idx))
        .ok_or_else(|| format!("no element labelled \"{idx}\""))
}

fn run(args: &[String]) -> Result<(), String> {
    let a = |i: usize| {
        args.get(i)
            .map(String::as_str)
            .ok_or_else(|| "missing argument (see --help)".to_string())
    };
    let cmd = args.first().map(String::as_str).unwrap_or("--help");

    if !matches!(cmd, "trust" | "perm" | "status" | "access" | "--help") && !anycu_ax::is_trusted()
    {
        return Err(
            "Accessibility is not granted to this app. Run `scripts/anycu.sh cli perm` and allow it."
                .into(),
        );
    }

    match cmd {
        "trust" => {
            let ok = anycu_ax::request_trust();
            println!("accessibility: {ok}");
            if !ok {
                println!(
                    "macOS is asking: open Settings and turn on \"AnyCU\", then run this again."
                );
                // Give the system prompt time to appear before this process exits.
                thread::sleep(Duration::from_secs(3));
            }
        }
        "apps" => {
            for app in running_apps() {
                println!("{:>6}  {:<45} {}", app.pid, app.bundle, app.name);
            }
        }
        "tree" => {
            let max = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1500);
            let (app, win, snap) = snapshot(a(1)?, max)?;
            print!("{}", snap.render());
            let text = snap.render();
            println!(
                "--\n{} · window {:?} · {} nodes shown / {} visited · {} chars (~{} tokens) · {:.1} ms{}",
                app.name,
                win.window_id(),
                snap.nodes.len(),
                snap.visited,
                text.len(),
                text.len() / 4,
                snap.elapsed.as_secs_f64() * 1000.0,
                if snap.truncated { " · truncated" } else { "" }
            );
        }
        "bench" => {
            let runs: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(20);
            let mut times = Vec::with_capacity(runs);
            let mut size = (0, 0, 0);
            for _ in 0..runs {
                let t = Instant::now();
                let (_, _, snap) = snapshot(a(1)?, 1500)?;
                let text = snap.render();
                times.push(t.elapsed().as_secs_f64() * 1000.0);
                size = (snap.nodes.len(), snap.visited, text.len());
            }
            times.sort_by(f64::total_cmp);
            let pct = |p: f64| times[((times.len() as f64 - 1.0) * p).round() as usize];
            println!(
                "{}: {runs} runs · p50 {:.1} ms · p95 {:.1} ms · max {:.1} ms · {} nodes / {} visited · {} chars (~{} tokens)",
                a(1)?,
                pct(0.5),
                pct(0.95),
                times[times.len() - 1],
                size.0,
                size.1,
                size.2,
                size.2 / 4
            );
        }
        "press" => {
            let (_, _, snap) = snapshot(a(1)?, 1500)?;
            let n = node(&snap, a(2)?)?;
            n.element
                .perform("AXPress")
                .map_err(|e| format!("AXPress failed: {e}"))?;
            println!(
                "pressed [{}] {}",
                n.index,
                n.title.clone().unwrap_or_default()
            );
        }
        "set" => {
            let (_, _, snap) = snapshot(a(1)?, 1500)?;
            let n = node(&snap, a(2)?)?;
            if n.secure {
                return Err("refused: secure text field".into());
            }
            n.element
                .set_string("AXValue", a(3)?)
                .map_err(|e| format!("set AXValue failed: {e}"))?;
            println!("set [{}]", n.index);
        }
        "type" => {
            let app = resolve(a(1)?)?;
            input::type_text(app.pid, a(2)?).map_err(|e| e.to_string())?;
            println!("typed {} chars into {}", a(2)?.chars().count(), app.name);
        }
        "key" => {
            let app = resolve(a(1)?)?;
            let combo = input::KeyCombo::parse(a(2)?).map_err(|e| e.to_string())?;
            input::press_key(app.pid, combo).map_err(|e| e.to_string())?;
            println!("pressed {} in {}", a(2)?, app.name);
        }
        "click" => {
            let (app, win, snap) = snapshot(a(1)?, 1500)?;
            let n = node(&snap, a(2)?)?;
            let at = n.center().ok_or("element has no frame")?;
            input::click(app.pid, win.window_id(), at, input::Button::Left, 1)
                .map_err(|e| e.to_string())?;
            println!("clicked [{}] at ({:.0}, {:.0})", n.index, at.x, at.y);
        }
        "parity" => parity(a(1)?, a(2)?)?,
        "status" => println!(
            "accessibility: {} · screen recording: {}",
            anycu_ax::is_trusted(),
            anycu_capture::has_permission()
        ),
        // Reads only: no prompt, and no app is asked anything.
        "access" => {
            println!("per-app access: {}", anycu_ax::has_per_app_access());
            println!("control: {:?}", anycu_ax::access());
            for bundle in &args[1..] {
                let t = Instant::now();
                let ok = anycu_ax::may_control(bundle);
                println!(
                    "{bundle}: {ok} ({:.2} ms)",
                    t.elapsed().as_secs_f64() * 1000.0
                );
            }
            // What the app asks after a change (`permissions.rs`): the same check in a new process.
            let t = Instant::now();
            let code = std::env::current_exe()
                .and_then(|exe| {
                    std::process::Command::new(exe)
                        .arg("--check-access")
                        .args(args.get(1))
                        .status()
                })
                .map(|s| s.code());
            println!(
                "new process: exit {code:?} ({:.0} ms; 64 + control 0 none, 1 chosen, 2 all + 4 recording preflight + 8 first app)",
                t.elapsed().as_secs_f64() * 1000.0
            );
            let (preflight, titles) = (
                anycu_capture::has_permission(),
                anycu_capture::sees_titles(),
            );
            println!("screen recording: preflight {preflight} · titles visible {titles}");
            // Without either, the probe could show macOS's prompt.
            if preflight || titles {
                let t = Instant::now();
                let works = anycu_capture::probe();
                println!(
                    "capture works: {works:?} ({:.0} ms)",
                    t.elapsed().as_secs_f64() * 1000.0
                );
            } else {
                println!("capture works: not tried (no permission)");
            }
        }
        "perm" => {
            let ax = anycu_ax::request_trust();
            let sr = anycu_capture::has_permission() || anycu_capture::request_permission();
            println!("accessibility: {ax} · screen recording: {sr}");
            if !ax || !sr {
                thread::sleep(Duration::from_secs(3));
            }
        }
        "shot" => {
            let (app, win, _) = snapshot(a(1)?, 50)?;
            let wid = win.window_id().ok_or("no window id")?;
            let shot = anycu_capture::capture_window(wid, Default::default())
                .map_err(|e| e.to_string())?;
            let out = a(2)?;
            std::fs::write(out, &shot.jpeg).map_err(|e| e.to_string())?;
            println!(
                "{} window {wid}: {}x{} px, {} KB, scale {:.2} px/pt, frame {:?} · {:.1} ms",
                app.name,
                shot.width,
                shot.height,
                shot.jpeg.len() / 1024,
                shot.scale,
                shot.frame,
                shot.elapsed.as_secs_f64() * 1000.0
            );
        }
        "unenhance" => {
            let app = resolve(a(1)?)?;
            println!(
                "{}: AXEnhancedUserInterface off: {}",
                app.name,
                Element::application(app.pid).disable_enhanced_ui()
            );
        }
        "menu" => {
            let app = resolve(a(1)?)?;
            let bar = Element::application(app.pid)
                .element_attr("AXMenuBar")
                .ok_or("no menu bar")?;
            for top in bar.elements_attr("AXChildren").into_iter().take(4) {
                println!("{}", top.str_attr("AXTitle").unwrap_or_default());
                for menu in top.elements_attr("AXChildren") {
                    for item in menu.elements_attr("AXChildren").into_iter().take(12) {
                        println!(
                            "   {:<28} char={:?} mods={:?} enabled={:?}",
                            item.str_attr("AXTitle").unwrap_or_default(),
                            item.attr("AXMenuItemCmdChar").ok().flatten(),
                            item.attr("AXMenuItemCmdModifiers").ok().flatten(),
                            item.attr("AXEnabled").ok().flatten()
                        );
                    }
                }
            }
        }
        "shotwid" => {
            let wid: u32 = a(1)?.parse().map_err(|_| "bad window id")?;
            let shot = anycu_capture::capture_window(wid, Default::default())
                .map_err(|e| e.to_string())?;
            std::fs::write(a(2)?, &shot.jpeg).map_err(|e| e.to_string())?;
            println!("window {wid}: {}x{} px", shot.width, shot.height);
        }
        "webtype" => {
            // Electron/Chromium keyboard check in one process: keep the web tree alive,
            // focus a text field (AX or a background click), type, read the value back.
            let pid: i32 = a(1)?.parse().map_err(|_| "pid")?;
            let how = a(2)?; // "ax" or "click"
            let text = a(3)?;
            let el = Element::application(pid);
            let _ = el.set_bool("AXManualAccessibility", true);
            let keep = el.keep_tree_alive();
            let win = el.windows().into_iter().next().ok_or("no window")?;
            let wid = win.window_id().ok_or("no window id")?;
            let mut field = None;
            for _ in 0..20 {
                let snap = anycu_ax::Snapshot::capture(&win, anycu_ax::Limits::default());
                field = snap
                    .nodes
                    .iter()
                    .find(|n| n.role == "AXTextField" && !n.secure)
                    .cloned();
                if field.is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            let f = field.ok_or("no text field")?;
            let origin = match win.attr("AXPosition").ok().flatten() {
                Some(Value::Point(p)) => p,
                _ => return Err("no origin".into()),
            };
            println!(
                "focus_without_raise: {:?}",
                input::skylight::focus_without_raise(pid, wid)
            );
            if how == "click" {
                let at = f.center().ok_or("no frame")?;
                input::skylight::click(pid, wid, at, origin, input::skylight::MouseButton::Left, 1)
                    .map_err(|e| e.to_string())?;
            } else {
                println!("AXFocused: {:?}", f.element.set_bool("AXFocused", true));
                if how == "prime" {
                    println!(
                        "prime: {:?}",
                        input::skylight::prime(pid, wid).map_err(|e| e.to_string())
                    );
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            input::type_text(pid, text).map_err(|e| e.to_string())?;
            std::thread::sleep(std::time::Duration::from_millis(400));
            println!("value now: {:?}", f.element.str_attr("AXValue"));
            drop(keep);
        }
        "webon" => {
            // Turn on a Chromium/Electron app's web accessibility tree: manual, enhanced, or both.
            let pid: i32 = a(1)?.parse().map_err(|_| "pid")?;
            let el = Element::application(pid);
            let how = a(2).unwrap_or("manual");
            if how.contains("manual") {
                println!(
                    "AXManualAccessibility: {:?}",
                    el.set_bool("AXManualAccessibility", true)
                );
            }
            if how.contains("enhanced") {
                println!(
                    "AXEnhancedUserInterface: {:?}",
                    el.set_bool("AXEnhancedUserInterface", true)
                );
            }
            if how.contains("observe") {
                let k = el.keep_tree_alive();
                println!("keep alive: {}", k.is_some());
                std::thread::sleep(std::time::Duration::from_millis(1500));
                std::mem::forget(k);
            }
            println!(
                "read back manual={:?} enhanced={:?}",
                el.attr("AXManualAccessibility").ok().flatten(),
                el.attr("AXEnhancedUserInterface").ok().flatten()
            );
        }
        "extrastree" => {
            // AX tree of a process's menu extras (and its open windows), or press/act on node <idx>.
            let pid: i32 = a(1)?.parse().map_err(|_| "pid")?;
            let app = Element::application(pid);
            let roots: Vec<Element> = app.elements_attr("AXChildren");
            let lim = Limits {
                prune: false,
                ..Limits::default()
            };
            let mut offset = 0u32;
            let target: Option<u32> = a(2).ok().and_then(|v| v.parse().ok());
            let action = a(3).unwrap_or("AXPress");
            for r in roots {
                let snap = Snapshot::capture(&r, lim.clone());
                if let Some(t) = target {
                    if t >= offset && t < offset + snap.nodes.len() as u32 {
                        let n = &snap.nodes[(t - offset) as usize];
                        println!(
                            "{action} [{t}] {:?}: {:?}",
                            n.description.as_ref().or(n.title.as_ref()),
                            n.element.perform(action)
                        );
                        return Ok(());
                    }
                } else {
                    for line in snap.render().lines() {
                        let (i, rest) = line.trim_start().split_once(']').unwrap_or(("[0", line));
                        let idx: u32 = i.trim_start_matches('[').parse().unwrap_or(0);
                        println!(
                            "[{}]{rest}   actions={:?}",
                            idx + offset,
                            snap.nodes
                                .get(idx as usize)
                                .map(|n| n.element.action_names())
                                .unwrap_or_default()
                        );
                    }
                }
                offset += snap.nodes.len() as u32;
            }
        }
        "probe" => {
            // Who owns an element (pid), its actions, and what a hit test at its centre finds.
            let (app, win, snap) = snapshot(a(1)?, 3000)?;
            let n = node(&snap, a(2)?)?;
            println!(
                "app pid {} · window {:?} pid {:?}",
                app.pid,
                win.window_id(),
                win.pid()
            );
            let rect = |e: &Element| match (
                e.attr("AXPosition").ok().flatten(),
                e.attr("AXSize").ok().flatten(),
            ) {
                (Some(Value::Point(p)), Some(Value::Size(s))) => {
                    Some((p.x, p.y, s.width, s.height))
                }
                _ => None,
            };
            println!(
                "window rect {:?} parent rect {:?}",
                rect(&win),
                win.element_attr("AXParent").and_then(|p| rect(&p))
            );
            println!(
                "element role {} pid {:?} frame {:?}",
                n.role,
                n.element.pid(),
                n.frame
            );
            println!("actions {:?}", n.element.action_names());
            for attr in ["AXVisibleRows", "AXRows", "AXVisibleChildren", "AXChildren"] {
                println!("{attr}: {}", n.element.elements_attr(attr).len());
            }
            if let Some(c) = n.center() {
                let hit = Element::application(app.pid).element_at(c.x, c.y);
                println!(
                    "hit at centre: {:?} {:?} pid {:?}",
                    hit.as_ref().and_then(|h| h.str_attr("AXRole")),
                    hit.as_ref().and_then(|h| h.str_attr("AXTitle")),
                    hit.as_ref().and_then(|h| h.pid())
                );
            }
        }
        "attr" => {
            // attr <app> <index> <name> [string value to set]
            let (_, _, snap) = snapshot(a(1)?, 3000)?;
            let n = node(&snap, a(2)?)?;
            if let Ok(v) = a(4) {
                println!("set {}: {:?}", a(3)?, n.element.set_string(a(3)?, v));
                std::thread::sleep(Duration::from_millis(300));
            }
            let v = n.element.attr(a(3)?);
            match v {
                Ok(Some(Value::Element(e))) => println!(
                    "{} -> element {:?} {:?}",
                    a(3)?,
                    e.str_attr("AXRole"),
                    e.str_attr("AXTitle")
                ),
                other => println!("{} -> {:?}", a(3)?, other),
            }
        }
        "nudge" => {
            // nudge <app> <index|=label> <how>: does asking about an element make a Chromium page that
            // isn't being drawn (its window on a desktop that isn't showing) report its changes? Prints
            // the element's AXValue before the question and for 600 ms after it. how: none, hitapp (a hit
            // test asked of the app), hitwin (of the window), focus (AXFocused set on it), or an action
            // and where it goes: <AXAction>@self, @page (the page around it) or @top (the outermost page).
            let (app, win, snap) = snapshot(a(1)?, 3000)?;
            let n = node(&snap, a(2)?)?;
            let p = n.center().ok_or("the element has no frame")?;
            let read = || n.element.str_attr("AXValue");
            let role = |e: Option<Element>| e.map(|e| e.str_attr("AXRole"));
            println!("before: {:?}", read());
            // The page around the element (`page`), or the outermost one (`top`: a frame's page lies in another).
            let web = |top: bool| {
                let mut found = None;
                let mut cur = Some(n.element.clone());
                while let Some(e) = cur {
                    if e.str_attr("AXRole").as_deref() == Some("AXWebArea") {
                        found = Some(e.clone());
                        if !top {
                            break;
                        }
                    }
                    cur = e.element_attr("AXParent");
                }
                found
            };
            match a(3).unwrap_or("none") {
                "hitapp" => println!(
                    "hitapp: {:?}",
                    role(Element::application(app.pid).element_at(p.x, p.y))
                ),
                "hitwin" => println!("hitwin: {:?}", role(win.element_at(p.x, p.y))),
                "focus" => println!("focus: {:?}", n.element.set_bool("AXFocused", true)),
                "none" => {}
                // <AXAction>@<self|page|top>
                how => {
                    let (action, at) = how
                        .split_once('@')
                        .ok_or("how: none or <AXAction>@<self|page|top>")?;
                    let target = match at {
                        "self" => Some(n.element.clone()),
                        "page" => web(false),
                        _ => web(true),
                    }
                    .ok_or("no page above it")?;
                    println!(
                        "{how}: {:?} (it lists {:?})",
                        target.perform(action),
                        target.action_names()
                    );
                }
            }
            let t0 = Instant::now();
            for ms in [30u64, 100, 200, 400, 600] {
                std::thread::sleep(Duration::from_millis(ms).saturating_sub(t0.elapsed()));
                println!("after {ms} ms: {:?}", read());
            }
        }
        "act" => {
            // act <app> <index> <AXAction>
            let (_, _, snap) = snapshot(a(1)?, 3000)?;
            let n = node(&snap, a(2)?)?;
            println!(
                "{} on [{}] {}: {:?}",
                a(3)?,
                n.index,
                n.role,
                n.element.perform(a(3)?)
            );
        }
        "attrs" => {
            // attrs <app> <index>: each attribute with whether it can be set and
            // its value, then the element's actions (coexist spike: what tells a
            // plain <input> from a rich editor, and is AXValue settable).
            let (_, _, snap) = snapshot(a(1)?, 3000)?;
            let n = node(&snap, a(2)?)?;
            println!("[{}] {} {:?}", n.index, n.role, n.subrole);
            for name in n.element.attr_names() {
                let settable = n.element.is_settable(&name);
                let v = match n.element.attr(&name) {
                    Ok(Some(Value::Element(e))) => format!(
                        "element {:?} {:?}",
                        e.str_attr("AXRole"),
                        e.str_attr("AXTitle")
                    ),
                    Ok(Some(Value::Array(items))) => format!("array of {}", items.len()),
                    other => {
                        let t = format!("{other:?}");
                        t.chars().take(160).collect()
                    }
                };
                println!("  {name:<40} settable {settable:<5} {v}");
            }
            println!("actions: {:?}", n.element.action_names());
        }
        "secureinput" => {
            // Coexist spike: is secure event input on (and is it global?), and
            // does the HID key-down counter move for hardware keys only?
            let on = unsafe { anycu_sys::IsSecureEventInputEnabled() } != 0;
            let count = unsafe {
                anycu_sys::CGEventSourceCounterForEventType(
                    anycu_sys::kCGEventSourceStateHIDSystemState,
                    anycu_sys::kCGEventKeyDown,
                )
            };
            println!(
                "secure event input: {on} · HID key-down counter: {count} · front pid {:?}",
                workspace_front_pid()
            );
        }
        "attrnames" => {
            let (_, _, snap) = snapshot(a(1)?, 3000)?;
            let n = node(&snap, a(2)?)?;
            println!("{:?}", n.element.attr_names());
        }
        "focus" => {
            let app = resolve(a(1)?)?;
            let el = Element::application(app.pid);
            match el.element_attr("AXFocusedUIElement") {
                Some(f) => println!(
                    "focused: {:?} {:?} value {:?} pid {:?} range {:?}",
                    f.str_attr("AXRole"),
                    f.str_attr("AXIdentifier"),
                    f.str_attr("AXValue"),
                    f.pid(),
                    f.attr("AXSelectedTextRange")
                ),
                None => println!("focused: none ({:?})", el.attr("AXFocusedUIElement")),
            }
        }
        "rows" => {
            let (_, _, snap) = snapshot(a(1)?, 3000)?;
            let n = node(&snap, a(2)?)?;
            let rows = n.element.elements_attr("AXRows");
            let vis = n.element.elements_attr("AXVisibleRows");
            let pos: Vec<Option<usize>> = vis
                .iter()
                .map(|v| rows.iter().position(|r| r.same(v)))
                .collect();
            println!(
                "rows {} visible {} positions {:?}",
                rows.len(),
                vis.len(),
                pos
            );
            let parent = n.element.element_attr("AXParent");
            println!(
                "parent {:?}",
                parent.as_ref().and_then(|p| p.str_attr("AXRole"))
            );
            if let Some(p) = parent {
                let bar = p.element_attr("AXVerticalScrollBar");
                println!(
                    "bar {:?} value {:?}",
                    bar.as_ref().and_then(|b| b.str_attr("AXRole")),
                    bar.as_ref().map(|b| b.attr("AXValue"))
                );
            }
            if let Some(v) = a(4).ok().and_then(|v| v.parse::<f64>().ok()) {
                let bar = n
                    .element
                    .element_attr("AXParent")
                    .and_then(|p| p.element_attr("AXVerticalScrollBar"))
                    .ok_or("no bar")?;
                println!("set bar {v}: {:?}", bar.set_number("AXValue", v));
                std::thread::sleep(Duration::from_millis(300));
                println!("bar now {:?}", bar.attr("AXValue"));
                let cell = rows
                    .get(40)
                    .and_then(|r| r.elements_attr("AXChildren").into_iter().next());
                println!("cell actions {:?}", cell.as_ref().map(|c| c.action_names()));
            }
            if let Some(t) = a(3).ok().and_then(|v| v.parse::<usize>().ok()) {
                println!(
                    "scroll to {t}: {:?}",
                    rows.get(t).map(|r| r.perform("AXScrollToVisible"))
                );
                std::thread::sleep(Duration::from_millis(300));
                let vis = n.element.elements_attr("AXVisibleRows");
                let pos: Vec<Option<usize>> = vis
                    .iter()
                    .map(|v| rows.iter().position(|r| r.same(v)))
                    .collect();
                println!("now visible {:?}", pos);
            }
        }
        "kids" => {
            let (_, win, _) = snapshot(a(1)?, 10)?;
            for k in win.elements_attr("AXChildren") {
                let rect = match (
                    k.attr("AXPosition").ok().flatten(),
                    k.attr("AXSize").ok().flatten(),
                ) {
                    (Some(Value::Point(p)), Some(Value::Size(s))) => {
                        Some((p.x, p.y, s.width, s.height))
                    }
                    _ => None,
                };
                println!(
                    "{:?} {:?} {:?} {:?}",
                    k.str_attr("AXRole"),
                    k.str_attr("AXSubrole"),
                    k.str_attr("AXTitle"),
                    rect
                );
            }
        }
        "axkids" => {
            // Children of a process's application element (and one level down), with roles.
            let pid: i32 = a(1)?.parse().map_err(|_| "pid")?;
            let app = Element::application(pid);
            for attr in ["AXChildren", "AXWindows"] {
                for (i, k) in app.elements_attr(attr).into_iter().enumerate() {
                    println!(
                        "{attr}[{i}] {:?} {:?} {:?} {:?}",
                        k.str_attr("AXRole"),
                        k.str_attr("AXSubrole"),
                        k.str_attr("AXTitle"),
                        k.str_attr("AXDescription")
                    );
                    for (j, g) in k
                        .elements_attr("AXChildren")
                        .into_iter()
                        .enumerate()
                        .take(40)
                    {
                        println!(
                            "   [{j}] {:?} {:?} {:?} {:?}",
                            g.str_attr("AXRole"),
                            g.str_attr("AXIdentifier"),
                            g.str_attr("AXTitle"),
                            g.str_attr("AXDescription")
                        );
                    }
                }
            }
        }
        "extras" => {
            // Menu bar extras of a process (e.g. Control Center): list, or press one by index.
            let pid: i32 = a(1)?.parse().map_err(|_| "pid")?;
            let bar = Element::application(pid)
                .element_attr("AXExtrasMenuBar")
                .ok_or("no extras menu bar")?;
            let items = bar.elements_attr("AXChildren");
            if let Ok(i) = a(2).and_then(|v| v.parse::<usize>().map_err(|e| e.to_string())) {
                println!(
                    "press: {:?}",
                    items.get(i).ok_or("no item")?.perform("AXPress")
                );
            } else {
                for (i, it) in items.iter().enumerate() {
                    println!(
                        "{i}: {:?} {:?} {:?}",
                        it.str_attr("AXTitle"),
                        it.str_attr("AXDescription"),
                        it.str_attr("AXIdentifier")
                    );
                }
            }
        }
        "winmove" => {
            // winmove <app> <window id> <x> <y> [w h] [raise]: moves a window (experiments).
            let app = resolve(a(1)?)?;
            let id: u32 = a(2)?.parse().map_err(|e| format!("{e}"))?;
            let n = |i: usize| a(i).and_then(|v| v.parse::<f64>().map_err(|e| e.to_string()));
            let el = Element::application(app.pid);
            let w = el
                .windows()
                .into_iter()
                .find(|w| w.window_id() == Some(id))
                .ok_or("no window")?;
            if let (Ok(ww), Ok(h)) = (n(5), n(6)) {
                println!("size: {:?}", w.set_size("AXSize", ww, h));
            }
            println!("position: {:?}", w.set_point("AXPosition", n(3)?, n(4)?));
            if std::env::args().any(|x| x == "raise") {
                println!("raise: {:?}", w.perform("AXRaise"));
            }
            println!(
                "now {:?} {:?}",
                w.attr("AXPosition").ok().flatten(),
                w.attr("AXSize").ok().flatten()
            );
        }
        "winflag" => {
            // winflag <app> <window id> <AXFullScreen|AXMinimized> <true|false>: sets a window's flag.
            let app = resolve(a(1)?)?;
            let id: u32 = a(2)?.parse().map_err(|e| format!("{e}"))?;
            let w = Element::application(app.pid)
                .windows()
                .into_iter()
                .find(|w| w.window_id() == Some(id))
                .ok_or("no window")?;
            println!("{:?}", w.set_bool(a(3)?, a(4)? == "true"));
        }
        "winclose" => {
            // winclose <app> <end of a document's path>: presses the close button of the window that shows
            // that document, and of no other (tests: the documents they opened themselves). Out of full
            // screen first, which a test may have left it in.
            let app = resolve(a(1)?)?;
            let doc = format!("/{}", a(2)?);
            for w in Element::application(app.pid).windows() {
                if w.str_attr("AXDocument").is_some_and(|d| d.ends_with(&doc)) {
                    if w.bool_attr("AXFullScreen") == Some(true) {
                        let _ = w.set_bool("AXFullScreen", false);
                        std::thread::sleep(std::time::Duration::from_secs(2));
                    }
                    let button = w.element_attr("AXCloseButton").ok_or("no close button")?;
                    println!("{:?}", button.perform("AXPress"));
                }
            }
        }
        "wins" => {
            // Windows of an app with their main/focused flags.
            let app = resolve(a(1)?)?;
            let el = Element::application(app.pid);
            let focused = el
                .element_attr("AXFocusedWindow")
                .and_then(|w| w.window_id());
            let main = el.element_attr("AXMainWindow").and_then(|w| w.window_id());
            println!("focused window {focused:?}, main window {main:?}");
            if let Ok(id) = a(2).and_then(|v| v.parse::<u32>().map_err(|e| e.to_string())) {
                let w = el
                    .windows()
                    .into_iter()
                    .find(|w| w.window_id() == Some(id))
                    .ok_or("no window")?;
                println!("set AXMain: {:?}", w.set_bool("AXMain", true));
                std::thread::sleep(std::time::Duration::from_millis(100));
                println!(
                    "main now {:?}",
                    el.element_attr("AXMainWindow").and_then(|w| w.window_id())
                );
            }
            for w in el.windows() {
                println!(
                    "  {:?} {:?} main={:?} minimized={:?}",
                    w.window_id(),
                    w.str_attr("AXTitle").unwrap_or_default(),
                    w.attr("AXMain").ok().flatten(),
                    w.attr("AXMinimized").ok().flatten()
                );
            }
        }
        "screencrop" => {
            // Crop of the screen (x y w h in points) via the system tool, under this app's permission.
            let (x, y, w, h, out) = (a(1)?, a(2)?, a(3)?, a(4)?, a(5)?);
            let st = std::process::Command::new("/usr/sbin/screencapture")
                .args(["-x", "-R", &format!("{x},{y},{w},{h}"), out])
                .status()
                .map_err(|e| e.to_string())?;
            println!("screencapture: {st}");
        }
        "sky" => println!("{:?}", input::skylight::availability()),
        "selprobe" => {
            // selprobe <app@window> <index>: ways to select an item in a list
            // (a system panel's icon view): which one enables an "Open" button.
            let (_, win, snap) = snapshot(a(1)?, 3000)?;
            let n = node(&snap, a(2)?)?;
            let mut chain = vec![n.element.clone()];
            let mut cur = n.element.clone();
            for _ in 0..6 {
                match cur.element_attr("AXParent") {
                    Some(p) => {
                        chain.push(p.clone());
                        cur = p;
                    }
                    None => break,
                }
            }
            for (i, e) in chain.iter().enumerate() {
                println!(
                    "chain[{i}] {:?} {:?} actions {:?}",
                    e.str_attr("AXRole"),
                    e.str_attr("AXSubrole"),
                    e.action_names()
                );
            }
            let open_enabled = || {
                let s = Snapshot::capture(&win, anycu_ax::Limits::default());
                s.nodes
                    .iter()
                    .find(|x| x.role == "AXButton" && x.title.as_deref() == Some("Open"))
                    .map(|x| x.enabled)
            };
            println!("Open enabled before: {:?}", open_enabled());
            for (li, l) in chain.iter().enumerate() {
                let role = l.str_attr("AXRole").unwrap_or_default();
                if !matches!(
                    role.as_str(),
                    "AXList" | "AXOutline" | "AXTable" | "AXGrid" | "AXGroup" | "AXScrollArea"
                ) {
                    continue;
                }
                for (ci, cand) in chain.iter().enumerate().take(li) {
                    for attr in ["AXSelectedChildren", "AXSelectedRows"] {
                        let r = l.set_elements(attr, std::slice::from_ref(cand));
                        thread::sleep(Duration::from_millis(150));
                        println!(
                            "set {attr} on chain[{li}] to [chain[{ci}]]: {r:?} → Open enabled {:?}",
                            open_enabled()
                        );
                    }
                }
            }
            for (ci, cand) in chain.iter().enumerate() {
                let r = cand.set_bool("AXSelected", true);
                thread::sleep(Duration::from_millis(150));
                println!(
                    "AXSelected=true on chain[{ci}]: {r:?} → Open enabled {:?}",
                    open_enabled()
                );
                let r = cand.set_bool("AXFocused", true);
                thread::sleep(Duration::from_millis(150));
                println!(
                    "AXFocused=true on chain[{ci}]: {r:?} → Open enabled {:?}",
                    open_enabled()
                );
            }
        }
        "typist" => {
            // typist <pid> <text> [interval_ms]: types one character at a time
            // into a process (posted to its pid, so to its key window), like a
            // person typing. Tests use it as "the user" working next to an agent.
            // With --after <file>, typing starts once that file exists (at most
            // 60 s later): tests use it to type into the gap after AnyCU
            // borrows focus (ANYCU_DEV_BORROW_MARK).
            let pid: i32 = a(1)?
                .parse()
                .map_err(|_| "pid must be a number".to_string())?;
            let text = a(2)?;
            let after = args
                .iter()
                .position(|x| x == "--after")
                .map(|i| a(i + 1).map(str::to_string))
                .transpose()?;
            let every: u64 = args
                .get(3)
                .filter(|s| *s != "--after")
                .and_then(|s| s.parse().ok())
                .unwrap_or(120);
            if let Some(f) = &after {
                let until = Instant::now() + Duration::from_secs(60);
                while !std::path::Path::new(f).exists() {
                    if Instant::now() > until {
                        return Err(format!("{f} didn't appear within 60 s; typed nothing"));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            let stamp = std::env::var_os("ANYCU_DEV_TYPIST_STAMP");
            for ch in text.chars() {
                // Lets a headless runtime in the same test see "the user" typing:
                // the file's time says when (keyboard idle), its length how many
                // keys (one byte each, the key count).
                if let Some(p) = &stamp {
                    use std::io::Write as _;
                    if let Ok(mut f) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(p)
                    {
                        let _ = f.write_all(b"k");
                    }
                }
                let s = ch.to_string();
                if ch == '\n' {
                    input::press_key(
                        pid,
                        input::KeyCombo::parse("Return").map_err(|e| e.to_string())?,
                    )
                    .map_err(|e| e.to_string())?;
                } else {
                    input::type_text(pid, &s).map_err(|e| e.to_string())?;
                }
                std::thread::sleep(Duration::from_millis(every));
            }
            println!("typed {} chars", text.chars().count());
        }
        "bgclick" => {
            let (app, win, snap) = snapshot(a(1)?, 1500)?;
            let n = node(&snap, a(2)?)?;
            let at = n.center().ok_or("element has no frame")?;
            let wid = win.window_id().ok_or("no window id")?;
            let origin = match win.attr("AXPosition").ok().flatten() {
                Some(Value::Point(p)) => p,
                _ => return Err("window has no position".into()),
            };
            let count: u8 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
            let front = focused_pid();
            let cursor = input::cursor_location();
            let t = Instant::now();
            let focus = input::skylight::focus_without_raise(app.pid, wid);
            input::skylight::click(
                app.pid,
                wid,
                at,
                origin,
                input::skylight::MouseButton::Left,
                count,
            )
            .map_err(|e| e.to_string())?;
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            println!(
                "bgclick [{}] at ({:.0},{:.0}) · focus_without_raise: {:?} · {:.0} ms · front unchanged: {} · cursor unchanged: {}",
                n.index,
                at.x,
                at.y,
                focus,
                ms,
                focused_pid() == front,
                input::cursor_location() == cursor
            );
        }
        "fwr" => {
            // Focus-without-raise on a window, then what the app says about it (no keys sent).
            let (app, win, _) = snapshot(a(1)?, 10)?;
            let el = Element::application(app.pid);
            let show = |tag: &str| {
                println!(
                    "{tag}: window AXMain {:?} AXFocused {:?} · app AXFocusedWindow {:?} · focused element {:?} in this window {:?}",
                    win.bool_attr("AXMain"),
                    win.bool_attr("AXFocused"),
                    el.element_attr("AXFocusedWindow")
                        .and_then(|w| w.str_attr("AXTitle")),
                    el.element_attr("AXFocusedUIElement")
                        .and_then(|f| f.str_attr("AXRole")),
                    el.element_attr("AXFocusedUIElement")
                        .map(|f| anycu_ax::Element::same(
                            &f.element_attr("AXWindow").unwrap_or(f.clone()),
                            &win
                        )),
                );
            };
            show("before");
            let r = win
                .window_id()
                .map(|wid| input::skylight::focus_without_raise(app.pid, wid));
            println!("focus_without_raise: {r:?}");
            thread::sleep(Duration::from_millis(100));
            show("after");
        }
        "axfocus" => {
            // Sets AXFocused on one element (and AXMain on its window); no input is sent.
            let (_app, win, snap) = snapshot(a(1)?, 400)?;
            let n = node(&snap, a(2)?)?;
            let m = win.set_bool("AXMain", true);
            let f = n.element.set_bool("AXFocused", true);
            println!("AXMain {m:?} · AXFocused on [{}] {f:?}", n.index);
        }
        "sysfocus" => {
            // Where the keyboard goes system-wide (AXFocusedApplication), vs the front app.
            let sw = Element::system_wide();
            let app = sw.element_attr("AXFocusedApplication");
            let el = sw.element_attr("AXFocusedUIElement");
            println!(
                "system focus: app pid {:?}, element {:?} in pid {:?} · front window owner {:?}",
                app.as_ref().and_then(|a| a.pid()),
                el.as_ref().and_then(|e| e.str_attr("AXRole")),
                el.as_ref().and_then(|e| e.pid()),
                focused_pid()
            );
        }
        "axfront" => {
            // What a click on the preview does: the app brings itself forward.
            let app = resolve(a(1)?)?;
            let r = Element::application(app.pid).set_bool("AXFrontmost", true);
            println!("AXFrontmost on pid {}: {r:?}", app.pid);
        }
        "front" => {
            println!(
                "front window owner: {:?} · workspace front: {:?}",
                focused_pid(),
                workspace_front_pid()
            );
        }
        _ => {
            println!(
                "{}",
                include_str!("lib.rs")
                    .lines()
                    .take_while(|l| l.starts_with("//!"))
                    .map(|l| l.trim_start_matches("//!"))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
    }
    Ok(())
}

/// Types into a background app while sampling the user's cursor and focused
/// app every 10 ms. Pass = no cursor movement and no focus change.
fn parity(q: &str, text: &str) -> Result<(), String> {
    let app = resolve(q)?;
    let front_before = focused_pid();
    if front_before == Some(app.pid) {
        return Err(format!(
            "{} is the front app; bring another app to the front first",
            app.name
        ));
    }
    let cursor_before = input::cursor_location();
    let stop = Arc::new(AtomicBool::new(false));
    let watcher = {
        let stop = stop.clone();
        thread::spawn(move || {
            let (mut moves, mut switches, mut samples) = (0u32, 0u32, 0u32);
            let (mut last_c, mut last_f) = (cursor_before, front_before);
            while !stop.load(Ordering::Relaxed) {
                let c = input::cursor_location();
                let f = focused_pid();
                if c != last_c {
                    moves += 1;
                    last_c = c;
                }
                if f != last_f {
                    switches += 1;
                    last_f = f;
                }
                samples += 1;
                thread::sleep(Duration::from_millis(10));
            }
            (moves, switches, samples)
        })
    };

    let before = value_of_focus(app.pid);
    thread::sleep(Duration::from_millis(200));
    let t = Instant::now();
    input::type_text(app.pid, text).map_err(|e| e.to_string())?;
    let typed_ms = t.elapsed().as_secs_f64() * 1000.0;
    thread::sleep(Duration::from_millis(400));
    stop.store(true, Ordering::Relaxed);
    let (moves, switches, samples) = watcher.join().unwrap();
    let after = value_of_focus(app.pid);
    let landed = match (&before, &after) {
        (Some(b), Some(a)) => a.len() > b.len() && a.contains(text),
        (None, Some(a)) => a.contains(text),
        _ => false,
    };

    println!(
        "app: {} (pid {}) · front app pid: {:?}",
        app.name, app.pid, front_before
    );
    println!(
        "typing: {} chars in {:.1} ms · text landed in focused element: {}",
        text.chars().count(),
        typed_ms,
        landed
    );
    println!(
        "watch: {samples} samples · front-app switches: {switches} · cursor moves: {moves} (typing sends no pointer events; moves are the user's mouse)"
    );
    println!(
        "RESULT: {}",
        if landed && switches == 0 {
            "PASS"
        } else {
            "FAIL"
        }
    );
    Ok(())
}

/// AXValue of the app's focused element (to confirm text landed).
fn value_of_focus(pid: i32) -> Option<String> {
    let el = Element::application(pid).element_attr("AXFocusedUIElement")?;
    match el.attr("AXValue").ok().flatten()? {
        Value::Str(s) => Some(s),
        _ => None,
    }
}

/// Runs the dev CLI with `args` (no program name). Returns the exit code.
pub fn run_cli(args: &[String]) -> i32 {
    match run(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}
