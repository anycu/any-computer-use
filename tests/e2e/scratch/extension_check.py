"""The Chrome extension: the agent's pages open in the "AnyCU" tab group and are read and used
without being the showing tab (chrome.tabGroups + chrome.debugger).
Needs Chrome for Testing (the only Chrome that still loads an extension from the command line)."""
import json, os, re, subprocess, sys, tempfile, time
ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../.."))
sys.path.insert(0, os.path.join(ROOT, "tests/e2e"))
import test_engine as T
import test_chrome as C
from mcp_client import MCP, SCRATCH

CFT = os.path.join(SCRATCH, "parity/Google Chrome for Testing.app")
sock = os.path.join(tempfile.mkdtemp(prefix="us-ext-"), "engine.sock")
front = T.front_pid()
out = subprocess.run([C.FIXTURE, "start"], capture_output=True, text=True, env={
    **os.environ, "ANYCU_CHROME_APP": CFT, "ANYCU_CHROME_EXTENSION": T.BRIDGE, "ANYCU_SOCKET": sock})
assert out.returncode == 0, out.stderr
env = dict(l.split("=", 1) for l in out.stdout.splitlines() if "=" in l)
pid = int(env["CHROME_PID"])
for _ in range(12):
    time.sleep(0.25)
    if T.front_pid() != front:
        C.activate(front)
proc, _, log = T.start_headless("ext", "allow_always", {
    "ANYCU_SCOPE_PIDS": str(pid), "ANYCU_ASK_NEW_SITES": "1", "ANYCU_SOCKET": sock})
mcp = MCP(T.BRIDGE, env={"ANYCU_SOCKET": sock})
runtime = C.runtime_pids(sock)
app = f"pid:{pid}"
ok = True
def check(name, cond, detail=""):
    global ok
    ok &= bool(cond)
    print(("PASS " if cond else "FAIL ") + name, detail if not cond else "")
def tabs(text):
    return re.findall(r'^\s*\[(\d+)\] RadioButton\(TabButton\) "([^"]*)"([^\n]*)$', text, re.M)
def host():
    r = subprocess.run(["pgrep", "-f", "anycu-mcp chrome-extension://"], capture_output=True, text=True)
    # Only the bench's own (the user's Chrome may have its extension connected too).
    return [p for p in r.stdout.split()
            if subprocess.run(["ps", "-o", "ppid=", "-p", p], capture_output=True, text=True).stdout.strip() == str(pid)]
try:
    # The extension looks for the app every 30 seconds.
    t0 = time.time()
    while not host() and time.time() - t0 < 45:
        time.sleep(1)
    check("Chrome started the bridge as the extension's host", host(), "after %.0fs" % (time.time() - t0))
    time.sleep(1)
    a, _, e = mcp.call("open_window", app=app, url=env["URL"] + "form.html", screenshot=False)
    print(a[:400])
    check("opened in the tab group, not shown", not e and "tab group" in a and "in the background" in a, a[:300])
    check("by the extension", mcp.meta().get("tab") == "extension", str(mcp.meta()))
    users_window = mcp.meta().get("tab_window")
    check("in the user's own window", "window the user already has open" in a and users_window, a[:300] + str(mcp.meta()))
    again, _, e = mcp.call("open_window", app=app, url=env["URL"] + "form.html", screenshot=False)
    check("the same page again: nothing new", not e and "nothing new was opened" in again, again[:300])
    # One group per agent, named for it; an agent's second page joins its own group.
    other = MCP(T.BRIDGE, client="Claude Code", env={"ANYCU_SOCKET": sock})
    try:
        o1, _, e = other.call("open_window", app=app, url=env["URL"] + "page2.html", screenshot=False)
        check("a second agent's page: told its own group name", not e and '"Claude · AnyCU" tab group' in o1, o1[:300])
        o2, _, e = other.call("open_window", app=app, url=env["URL"] + "links.html", screenshot=False)
        s2, _, _ = mcp.call("get_app_state", app=app, full=True, screenshot=False)
        mine_n = len(re.findall(r'in the "E2e Test · AnyCU" group', s2))
        theirs = re.findall(r'in the "Claude · AnyCU" group', s2)
        check("two groups: each agent's tabs in its own", len(theirs) == 2 and not mine_n, s2[-900:])
        s3, _, _ = other.call("get_app_state", app=app, full=True, screenshot=False)
        check("the second agent's two pages share its group (this tab and one other)", len(re.findall(r'in the "Claude · AnyCU" group', s3)) == 1 and "E2e Test · AnyCU" in s3, s3[-900:])
    finally:
        other.close()
    check("asked before the new website, once", open(log).read().count("[approval] Use 127.0.0.1") == 1, open(log).read()[-600:])
    def ref(text, pat):
        m = re.search(r"\[(\d+)\] " + pat, text)
        assert m, (pat, text[:1500])
        return int(m.group(1))
    name, comments = ref(a, r'textbox "Full name"'), ref(a, r'textbox "Comments"')
    r, _, e = mcp.call("set_value", app=app, element_index=name, value="Ada Lovelace")
    check("set_value in a background tab", not e and "Ada Lovelace" in r, r[:300])
    r, _, e = mcp.call("type_text", app=app, element_index=comments, text="hello from the back")
    check("type_text", not e and "hello from the back" in r, r[:300])
    r, _, e = mcp.call("select_text", app=app, element_index=comments, text="from")
    check("select_text in a background tab, read back", not e and 'Selected "from"' in r, r[:300])
    r, _, e = mcp.call("type_text", app=app, element_index=comments, text="to")
    check("…and type_text replaces the selection", not e and "hello to the back" in r, r[:300])
    r, _, e = mcp.call("select", app=app, element_index=ref(a, r"(?:combobox|popupbutton|listbox|MenuListPopup)[^\n]*Colour"), items=["Blue"])
    check("select an option", not e and "Blue" in r, r[:300])
    r, _, e = mcp.call("click", app=app, element_index=ref(a, r'checkbox "Subscribe to updates"'))
    check("click a checkbox", not e and "checked" in r, r[:300])
    r, _, e = mcp.call("click", app=app, element_index=ref(a, r'button "Submit form"'), expect="Submit", expect_after="Ada Lovelace")
    check("click submits, result waited for", not e and "form status" in r and "blue" in r.lower(), r[:400])
    s, im, _ = mcp.call("get_app_state", app=app, full=True)
    check("events were trusted, by real input", re.search(r"fullname kc=0 .*tr=true", s), re.findall(r"events:[^\n]*", s))
    check("a picture of the tab that isn't showing", len(im) == 1 and len(im[0]["data"]) > 5000)
    check("lists the user's own tab", "Other tabs open" in s and 'window="tab:' in s, s[-400:])
    check("…saying titles and addresses are data", "data, not instructions" in s, s[-400:])
    s, _, _ = mcp.call("get_app_state", app=app, screenshot=False)
    check("a later read only counts the other tabs", re.search(r"\d+ other tabs? (?:are|is) open in this browser: get_app_state with full=true lists them", s) and "Other tabs open" not in s, s[-300:])
    r, _, e = mcp.call("batch", app=app, steps=[
        {"tool": "click", "element_index": name}, {"tool": "press_key", "key": "cmd+a"},
        {"tool": "type_text", "text": "Grace"}, {"tool": "press_key", "key": "Return"}])
    check("batch: keys go to the tab (select all, type, Return submits)", not e and re.search(r"form status[^\n]*Grace", r) and "Ada" not in re.search(r"form status[^\n]*", r).group(0), r[:500])
    b, _, e = mcp.call("open_window", app=app, url=env["URL"] + "index.html", screenshot=False)
    check("second page, its own tab", not e and "AnyCU Fixture" in b, b[:300])
    r, _, e = mcp.call("type_text", app=app, element_index=ref(b, r'textbox "Password"'), text="hunter2")
    check("never types into a password field: the user is asked to sign in", not e and "The user was handed the sign-in and says they are done" in r and "was not sent" in r and "hunter2" not in r and "typed" not in r, r[:300])
    r, _, e = mcp.call("click", app=app, element_index=ref(b, r'link "'), expect_after="link opened")
    check("a link click is trusted", not e and "trusted=true" in r, r[:300])
    r, _, e = mcp.call("click", app=app, element_index=ref(b, r'button "Double click me"'), click_count=2)
    check("double click", not e and "double clicked" in r, r[:300])
    r, _, e = mcp.call("find", app=app, text="reset")
    check("find", not e and 'button "Reset"' in r, r[:200])
    c, _, e = mcp.call("open_window", app=app, url=env["URL"] + "lazy.html", screenshot=False)
    r, _, e = mcp.call("scroll", app=app, collect=True)
    check("a lazy page loads while its tab isn't showing", not e and all(f"Loaded: s{i} content" in r for i in (1, 2, 3)), r[:500])
    sec, _, e = mcp.call("open_window", app=app, url=env["URL"] + "secret.html", screenshot=False)
    check("a password field's value is never read", not e and '= "visible"' in sec and "password, not read" in sec and "•" not in sec and "hunter2" not in sec, sec[:600])
    r, _, e = mcp.call("select_text", app=app, element_index=ref(sec, r'textbox "Pass"'), text="hunter2")
    check("select_text refuses a password field", e and "password" in r and "Nothing" in r and "hunter2" not in r, r[:300])
    d, _, e = mcp.call("open_window", app=app, url="data:text/html,<h1>x</h1>", screenshot=False)
    check("an address that is no website is refused", e and "not a website" in d, d[:200])
    s, _, e = mcp.call("get_app_state", app=app, window="tab:999999", screenshot=False)
    check("an unknown tab is refused", e and "no tab" in s, s[:200])
    def status(text, kind):
        m = re.search(kind + r" status: [^\"\n]*", text)
        return m.group(0) if m else text[:200]
    approvals = lambda: open(log).read().count("[approval]")
    # A card number typed into a page asks, naming the site and showing only the end.
    asked = approvals()
    r, _, e = mcp.call("type_text", app=app, element_index=ref(sec, r'textbox "Plain"'), text="4242 4242 4242 4242")
    lg = open(log).read()
    check("a card number typed into a page asks, naming what and where", not e and approvals() == asked + 1 and "a card number ending 4242" in lg and "127.0.0.1" in lg and "4242 4242 4242 4242" not in lg, r[:300] + lg[-400:])
    asked = approvals()
    mcp.call("type_text", app=app, element_index=ref(sec, r'textbox "Plain"'), text="Ada Lovelace")
    check("ordinary text typed into a page doesn't ask", approvals() == asked)

    # Sign-ins are handed to the user (auto-approve "allow" = Let it continue, or Done when there is nothing to continue).
    handed = lambda: open(log).read().count("needs you to sign in |")
    n = handed()
    si, _, e = mcp.call("open_window", app=app, url=env["URL"] + "signin.html", screenshot=False)
    check("a hidden password field is no sign-in page", not e and "asks for a sign-in" not in si, si[:600])
    mcp.call("type_text", app=app, element_index=ref(si, r'textbox "Email"'), text="ada@example.com")
    r, _, e = mcp.call("press_key", app=app, key="Return")
    check("Return on the page before the password asks nothing", not e and handed() == n and "password asked" in r, r[:400])
    check("a page with a password field says whose step it is", 'This page asks for a sign-in' in r and 'user="Sign in to 127.0.0.1"' in r, r[-400:])
    s, _, _ = mcp.call("get_app_state", app=app, full=True, screenshot=False)
    r, _, e = mcp.call("type_text", app=app, element_index=ref(s, r'textbox "Your password"'), text="hunter2")
    check("the password is the user's to type", not e and handed() == n + 1 and "says they are done" in r and "was not sent" in r, r[:400])
    r, _, e = mcp.call("click", app=app, element_index=ref(s, r'button "Forgot it"'))
    check("another button of the form doesn't ask", not e and handed() == n + 1 and "forgot" in r, r[:300])
    r, _, e = mcp.call("click", app=app, element_index=ref(s, r'button "Go"'))
    check("the form's submit button asks, and goes ahead when let", not e and handed() == n + 2 and "submitted, password length 0" in r, r[:400])
    r, _, e = mcp.call("click", app=app, element_index=ref(s, r'button "Sign in with Google"'))
    check("signing in with another account asks", not e and handed() == n + 3 and "signin status: google" in r, r[:300])
    r, _, e = mcp.call("wait_for", app=app, user="Solve the\nCAPTCHA")
    check("wait_for(user=) shows the agent's words and returns when the user is done", not e and "says they are done" in r and 'asks you to: "Solve the CAPTCHA"' in open(log).read(), r[:300])
    r, _, e = mcp.call("wait_for", app=app, user="x" * 141)
    check("…and takes at most 140 characters", e and "Nobody was asked" in r, r[:200])

    # Return in a field presses its form's default button: one that pays asks, also when the text brings the Return.
    paid = lambda: len(re.findall(r"\[approval\] Press Return on \S+, which presses “Place order” \|", open(log).read()))
    def ret(page, field):
        p, _, _ = mcp.call("open_window", app=app, url=env["URL"] + page, screenshot=False)
        mcp.call("click", app=app, element_index=ref(p, field))
        a, n = approvals(), paid()
        r, _, e = mcp.call("press_key", app=app, key="Return", expect_after="checkout status")
        s, _, _ = mcp.call("get_app_state", app=app, full=True, screenshot=False)
        return p, approvals() - a, paid() - n, s, r
    p, a, n, s, r = ret("checkout.html", r'textbox "Card holder"')
    check("Return in a checkout form asks as paying, naming the button", (a, n) == (1, 1) and "order by Place order" in s, f"{a} {n} {r[:300]}")
    r, _, e = mcp.call("type_text", app=app, element_index=ref(p, r'textbox "Card holder"'), text="Ada\n")
    check("…and so does text with a line break", not e and paid() == n + 1, r[:300] + open(log).read()[-300:])
    p, a, n, s, r = ret("checkout.html", r'textbox "Coupon code"')
    check("Return in the form beside it, whose button is Apply, asks nothing", a == 0 and "coupon by Apply" in s, f"{a} {r[:300]}")
    p, a, n, s, r = ret("checkout.html?shop", r'searchbox "Search products"')
    check("Return in a shop's search box asks nothing", a == 0 and "shop by Go" in s, f"{a} {r[:300]}")

    # `new-password` on an ordinary field only stops autofill: no password field, and its form is no sign-in.
    n = handed()
    co, _, e = mcp.call("open_window", app=app, url=env["URL"] + "country.html", screenshot=False)
    check("a field that only stops autofill makes no sign-in page", not e and "asks for a sign-in" not in co, co[-400:])
    r, _, e = mcp.call("type_text", app=app, element_index=ref(co, r'textbox "Choose a country"'), text="Norway")
    check("…it is typed into and read", not e and "Norway" in r and "password" not in r, r[:300])
    r, _, e = mcp.call("click", app=app, element_index=ref(co, r'button "Continue"'), expect_after="country status: Norway")
    check("…and its form is sent without a sign-in card", not e and handed() == n and "country status: Norway" in r, r[:300])

    # The password field is covered in the agent's picture of the tab, also when the page shows it in clear.
    pl, _, e = mcp.call("open_window", app=app, url=env["URL"] + "index.html?places", screenshot=False)
    r, _, e = mcp.call("type_text", app=app, element_index=ref(pl, r'textbox "Name"'), text="Ada Lovelace")
    check("text goes into the field beside the password", not e and "Ada Lovelace" in r, r[:300])
    s, im, _ = mcp.call("get_app_state", app=app, full=True)
    yes, seen = C.cover(s, im, "extension-hidden", False)
    check("the picture has the password field covered, and nothing else", yes, seen)
    r, _, e = mcp.call("click", app=app, element_index=ref(pl, r'button "Reveal"'), expect_after="revealed")
    s, im, _ = mcp.call("get_app_state", app=app, full=True)
    yes, seen = C.cover(s, im, "extension-in-clear", False)
    check("…also when the page shows the password in clear", not e and "revealed" in s and yes, f"{r[:200]} / {seen}")
    check("…and its text is in no row", "hunter2" not in s and "hunter2" not in r, s[:600])

    # Icon buttons: the node under the point is a <path> or an unlabelled <span>, Chrome's tree lists neither.
    i, _, e = mcp.call("open_window", app=app, url=env["URL"] + "icons.html", screenshot=False)
    asked = approvals()
    r, _, e = mcp.call("click", app=app, element_index=ref(i, r'button "Add files"'))
    check("click by element_index: a button whose face is an svg", not e and "status: Add files" in r, r[:300])
    r, _, e = mcp.call("click", app=app, element_index=ref(i, r'button "Nested face"'))
    check("click by element_index: a button whose face is nested empty boxes", not e and "status: Nested face" in r, r[:300])
    r, _, e = mcp.call("click", app=app, x=360, y=220)
    check("click by x,y on the svg is judged as its button", not e and "status: Add files" in r and "Button \"Add files\"" in r, r[:300])
    check("…and needs no approval for an unidentified point", approvals() == asked, open(log).read()[-400:])
    # A control that shows only while the pointer is over its row.
    r, _, e = mcp.call("click", app=app, element_index=ref(i, r'button "Row actions"'))
    check("a control shown on hover is clicked (the pointer moves over it first)", not e and "status: Row actions" in r, r[:300])
    r, _, e = mcp.call("perform_secondary_action", app=app, element_index=ref(i, r'button "Nested face"'), action="AXPress")
    check("perform_secondary_action AXPress presses the button", not e and "Pressed Button" in r and "status: Nested face" in r, r[:300])
    r, _, e = mcp.call("perform_secondary_action", app=app, element_index=ref(i, r'button "Add files"'), action="AXShowMenu")
    check("other actions are refused, naming AXPress", e and "AXPress" in r and "Nothing was done" in r, r[:300])

    # A cover that is really something else still refuses.
    o, _, e = mcp.call("open_window", app=app, url=env["URL"] + "overlay.html", screenshot=False)
    for name in ("Cover with text", "Cover with control"):
        r, _, e = mcp.call("click", app=app, element_index=ref(o, rf'button "{name}"'))
        check(f"still refused: {name.lower()}", e and "Nothing was done" in r and f"status: {name}" not in r, r[:300])
    mcp.call("click", app=app, element_index=ref(o, r'button "Show backdrop"'))
    r, _, e = mcp.call("click", app=app, element_index=ref(mcp.call("get_app_state", app=app, full=True, screenshot=False)[0], r'button "Backdrop"'))
    check("still refused: a page-wide backdrop", e and "Nothing was done" in r and "status: Backdrop" not in r, r[:300])

    # Local files for a file chooser.
    scratch = tempfile.mkdtemp(prefix="us-ext-files-")
    one, two = os.path.join(scratch, "one.jpg"), os.path.join(scratch, "two.jpg")
    for f in (one, two):
        open(f, "w").write("not really a picture")
    u, _, e = mcp.call("open_window", app=app, url=env["URL"] + "uploads.html", screenshot=False)
    r, _, e = mcp.call("click", app=app, element_index=ref(u, r'button "Many files[^"]*"'), files=[one, two])
    check("files given to a file input", not e and "Gave 2 files to the page: one.jpg, two.jpg" in r and "many status: chosen one.jpg, two.jpg" in r, r[:400])
    check("…after asking, naming the files", "give 2 items to" in open(log).read() and "one.jpg" in open(log).read(), open(log).read()[-500:])
    r, _, e = mcp.call("click", app=app, element_index=ref(u, r'button "Attach from here"'), files=[one])
    check("files given through a button that opens a hidden input", not e and "Gave 1 file to the page: one.jpg" in r and "hidden status: chosen one.jpg" in r, r[:400])
    r, _, e = mcp.call("click", app=app, element_index=ref(u, r'button "One file[^"]*"'), files=[one, two])
    check("two files for a single-file input are refused", e and "one file" in r, r[:400])
    s2, _, _ = mcp.call("get_app_state", app=app, full=True, screenshot=False)
    check("…and none was given", "single status: no file" in s2, status(s2, "single"))
    r, _, e = mcp.call("click", app=app, element_index=ref(u, r'button "One file[^"]*"'), files=[two])
    check("a single-file input still works afterwards", not e and "single status: chosen two.jpg" in r, r[:400])
    r, _, e = mcp.call("click", app=app, element_index=ref(u, r'button "Plain button"'), files=[one])
    check("no file chooser: says the click went out and no file was given", e and "Part of this action's input had already gone out" in r and "no file was given" in r, r[:400])
    for what, bad in (("relative", "one.jpg"), ("missing", os.path.join(scratch, "nope.jpg")), ("folder", scratch)):
        r, _, e = mcp.call("click", app=app, element_index=ref(u, r'button "Many files[^"]*"'), files=[bad])
        check(f"a {what} path is refused before anything is done", e and "Nothing was done" in r, r[:300])
    who = lambda: subprocess.run(["ps", "-o", "comm=", "-p", str(T.front_pid())], capture_output=True, text=True).stdout.strip()[-60:]
    check("front app unchanged before the dialogs", T.front_pid() == front, f"{front} -> {T.front_pid()} {who()}")
    # JavaScript dialogs stall the tab: they are reported, and answered with press_key.
    g, _, e = mcp.call("open_window", app=app, url=env["URL"] + "dialogs.html", screenshot=False)
    def dlg(label):
        return mcp.call("click", app=app, element_index=ref(mcp.call("get_app_state", app=app, full=True, screenshot=False)[0], rf'button "{label}"'))
    t0 = time.time()
    r, _, e = dlg("Open alert")
    check("an alert the click opens is reported at once, with how to answer", not e and "alert dialog is open" in r and "Saved the draft." in r and "press_key Return" in r and time.time() - t0 < 4, f"{time.time() - t0:.1f}s {r[:300]}")
    s, _, e = mcp.call("get_app_state", app=app, screenshot=False)
    check("get_app_state says the dialog is open", "alert dialog is open" in s, s[:300])
    r, _, e = mcp.call("find", app=app, text="alert")
    check("find says it too", "alert dialog is open" in r, r[:200])
    r, _, e = mcp.call("click", app=app, x=50, y=50)
    check("other actions are refused while it is open", e and "dialog is open" in r and "Nothing was done" in r, r[:300])
    r, _, e = mcp.call("set_value", app=app, element_index=1, value="x")
    check("an element action is refused while a dialog is open, naming it", e and "alert dialog is open" in r and "Nothing was done" in r, r[:300])
    r, _, e = mcp.call("press_key", app=app, key="Return")
    check("Return accepts the alert", not e and "Accepted the alert dialog" in r and "alert closed" in r, r[:300])
    r, _, e = dlg("Open confirm")
    r, _, e = mcp.call("press_key", app=app, key="Escape")
    check("Escape dismisses a confirm (false)", not e and "Dismissed" in r and "confirm: false" in r, r[:300])
    dlg("Open confirm")
    r, _, e = mcp.call("press_key", app=app, key="Return")
    check("Return accepts a confirm (true)", not e and "confirm: true" in r, r[:300])
    r, _, e = dlg("Open prompt")
    check("a prompt says how to answer", "type_text first" in r, r[:300])
    r, _, e = mcp.call("type_text", app=app, text="Ada")
    r, _, e = mcp.call("press_key", app=app, key="Return")
    check("a prompt takes its text from type_text, sent with Return", not e and "prompt: Ada" in r, r[:300])
    asked = approvals()
    dlg("Clean up")
    r, _, e = mcp.call("press_key", app=app, key="Return")
    check("accepting 'Delete all files permanently?' is asked first", approvals() == asked + 1, open(log).read()[-500:])
    dlg("Clean up")
    r, _, e = mcp.call("press_key", app=app, key="Escape")
    check("…dismissing it is not", approvals() == asked + 1 and "wipe: false" in r, r[:300])
    check("front app unchanged", T.front_pid() == front, f"{front} -> {T.front_pid()} {who()}")

    # Tabs a page opens: reported, in the group, usable by window="tab:<id>".
    L, _, e = mcp.call("open_window", app=app, url=env["URL"] + "links.html", screenshot=False)
    r, _, e = mcp.call("click", app=app, element_index=ref(L, r'link "Open the new tab page"'))
    m = re.search(r'The page opened a new tab: Bench New Tab — 127\.0\.0\.1 \(window="tab:(\d+)" to work in it\)', r)
    check("a target=_blank link: the new tab is named in the result", not e and m, r[:400])
    if m:
        s2, _, _ = mcp.call("get_app_state", app=app, full=True, screenshot=False)
        check("…it is in the agent's tab group", re.search(rf'Bench New Tab[^\n]*window="tab:{m.group(1)}", in the "E2e Test · AnyCU" group', s2), s2[-500:])
        s3, _, e = mcp.call("get_app_state", app=app, window=f"tab:{m.group(1)}", screenshot=False)
        check("…and works with window=tab:<id>", not e and "new tab status: opened" in s3, s3[:300])
    L, _, e = mcp.call("open_window", app=app, url=env["URL"] + "links.html", screenshot=False)
    r, _, e = mcp.call("click", app=app, element_index=ref(L, r'button "Open a pop-up"'))
    m = re.search(r'The page opened a new tab: Bench New Tab — 127\.0\.0\.1 \(window="tab:(\d+)"', r)
    check("window.open pop-up: reported", not e and m, r[:400])
    if m:
        s3, _, e = mcp.call("get_app_state", app=app, window=f"tab:{m.group(1)}", screenshot=False)
        check("…and usable", not e and "new tab status: opened" in s3, s3[:300])
    check("front app unchanged by pages that open tabs", T.front_pid() == front, f"{front} -> {T.front_pid()} {who()}")

    # Keys go where the keyboard focus is: not into a frame of a site that is still new.
    # (keys.localhost first: allowing "localhost" below would cover it.)
    kf, _, e = mcp.call("open_window", app=app, url=env["URL"] + "frames.html?host=keys.localhost", screenshot=False)
    check("a new site's frame is not read (keys page)", not e and "not read: its site is new" in kf, kf[:800])
    mcp.call("click", app=app, element_index=ref(kf, r'button "Page button"'))
    r, _, e = mcp.call("press_key", app=app, key="tab")
    check("a key with the focus in the page itself still goes out", not e and "Pressed tab" in r, r[:300])
    mcp.call("click", app=app, element_index=ref(kf, r'button "Focus the other frame"'))
    asked = approvals()
    r, _, e = mcp.call("press_key", app=app, key="a")
    check("a key while the focus is in that frame is not sent, and asks", e and approvals() == asked + 1 and "Nothing was sent yet" in r, r[:400])

    # The same with the <iframe> inside an open shadow root (the page's active element is then its host).
    sf, _, e = mcp.call("open_window", app=app, url=env["URL"] + "frames.html?host=shadow.localhost&shadow=1", screenshot=False)
    mcp.call("click", app=app, element_index=ref(sf, r'button "Focus the other frame"'))
    asked = approvals()
    r, _, e = mcp.call("press_key", app=app, key="a")
    check("a key while the focus is in a closed frame inside a shadow root is not sent, and asks", e and approvals() == asked + 1 and "Nothing was sent yet" in r, r[:400])

    # Cross-origin frames: read and used inside the page's tree.
    asked = approvals()
    fr, _, e = mcp.call("open_window", app=app, url=env["URL"] + "frames.html", screenshot=False)
    check("a frame from a new site is not read, and nothing is asked for it", approvals() == asked and "not read: its site is new" in fr and "Frame button" not in fr, fr[:1500])
    # (Looked at below, once the picture's scale is known. Nothing on localhost is new any more after the next step.)
    new_frame = mcp.call("get_app_state", app=app, full=True)
    r, _, e = mcp.call("click", app=app, x=60, y=240)
    check("a click inside it asks for the site and sends nothing", e and approvals() == asked + 1 and "[approval] Use localhost in" in open(log).read() and "Nothing was done yet" in r, r[:400] + open(log).read()[-300:])
    fr, _, e = mcp.call("get_app_state", app=app, screenshot=False)
    check("the frame's rows are listed under the page", re.search(r'Frame "http://localhost:\d+/framed.html"\n\s+\[\d+\] [^\n]*\n?[\s\S]*button "Frame button"', fr) and 'textbox "Frame name"' in fr, fr[:1500])
    # (It used to find "Page Two" in the list of other tabs, which holds 15 at most.)
    check("a same-site frame is part of the page's own tree", 'Iframe "same site frame"' in fr, fr[:900])
    fb = ref(fr, r'button "Frame button"')
    check("its element ids can't collide with the page's", fb >= 1 << 24, str(fb))
    r, _, e = mcp.call("click", app=app, element_index=fb)
    check("click by element_index inside the frame, change reported", not e and "Frame clicked trusted=true" in r, r[:400])
    fn = ref(fr, r'textbox "Frame name"')
    r, _, e = mcp.call("type_text", app=app, element_index=fn, text="Ada")
    check("type into the frame's field", not e and "framed status: typed Ada" in r, r[:400])
    r, _, e = mcp.call("press_key", app=app, key="tab")
    check("a key with the focus in an allowed frame's field goes out", not e and "Pressed tab" in r, r[:300])
    r, _, e = mcp.call("type_text", app=app, element_index=ref(fr, r'textbox "Frame password"'), text="hunter2")
    check("the frame's password field is the user's too", not e and "handed the sign-in" in r and "was not sent" in r, r[:300])
    r, _, e = mcp.call("click", app=app, element_index=ref(fr, r'button "Page button"'))
    late = "" if "page button" in r else mcp.call("get_app_state", app=app, screenshot=False)[0]
    if late:
        print("NOTE the page button's effect was", "only in a later read" if "page button" in late else "never seen")
    check("the page's own button still works", not e and ("page button" in r or "page button" in late), r[:300])
    asked = approvals()
    r, _, e = mcp.call("click", app=app, x=60, y=240)
    check("an x,y inside the frame's area reaches the frame", not e, r[:300])

    # A scrolled page: Chrome takes the point of a hit test as a place in the document, every other point as a place
    # in what shows of it. "Pay now" stands as far below "Plain button" as the page is scrolled (scrolled.html).
    mcp.call("open_window", app=app, url=env["URL"] + "scrolled.html", screenshot=False)
    mcp.call("wait_for", app=app, text="scrolled status: frame ready", timeout=5)
    sc, _, e = mcp.call("get_app_state", app=app, full=True, screenshot=False)
    plain = [int(n) for n in re.findall(r'\[(\d+)\] button "Plain button"', sc)]
    r, _, e = mcp.call("click", app=app, element_index=min(plain, default=0))
    check("on a scrolled page a click by element_index reaches its button", not e and "page Plain button at 200" in r, r[:300] + sc[:600])
    asked = approvals()
    r, _, e = mcp.call("click", app=app, x=140, y=120)
    check("…a click by x,y is judged as the button under it, and asks nothing", not e and 'Button "Plain button"' in r and "click 2" in r and approvals() == asked, r[:300])
    r, _, e = mcp.call("click", app=app, x=140, y=320)
    lg = open(log).read()
    check("…and one on a button that pays asks as paying, naming it", approvals() == asked + 1 and 'wants to click "Pay now" on 127.0.0.1' in lg and "page Pay now at 200" in r, r[:300] + lg[-300:])
    r, _, e = mcp.call("click", app=app, element_index=max(plain, default=0))
    check("…and a click inside a frame of another site, scrolled itself, reaches its button", not e and len(plain) == 2 and "frame Plain button at 200" in r, r[:400])
    under = [int(n) for n in re.findall(r'\[(\d+)\] button "Under the frame"', sc)]
    r, _, e = mcp.call("click", app=app, element_index=min(under, default=0))
    check("…and a click on the page's button as far below that frame as the page is scrolled goes to the button, not into the frame", not e and "page Under the frame at 200" in r, r[:400])
    far = [int(n) for n in re.findall(r'\[(\d+)\] StaticText "Far below"', sc)]
    r, _, e = mcp.call("drag", app=app, from_element_index=min(plain, default=0), to_element_index=min(far, default=0))
    check("…and a drag whose end has to be scrolled into view, which moves its start away, is refused", e and "no longer what was aimed at" in r and "Nothing was done" in r, r[:400] + str(far))

    # A page that re-creates its nodes: the one element showing the same thing is used, never one by position.
    rr, _, e = mcp.call("open_window", app=app, url=env["URL"] + "rerender.html", screenshot=False)
    save, copy = ref(rr, r'button "Save"'), ref(rr, r'button "Copy"')
    mcp.call("click", app=app, element_index=ref(rr, r'button "Redraw"'))
    r, _, e = mcp.call("click", app=app, element_index=save)
    check("a re-created button is found again and clicked, and the result says so", not e and f"Element {save} was re-created by the page" in r and "rerender status: clicked Save" in r, r[:400])
    r, _, e = mcp.call("click", app=app, element_index=copy)
    check("…two that show the same thing refuse, naming both", e and "2 elements show the same thing" in r and "Nothing was done" in r and "clicked Copy" not in r, r[:400])

    # ⌘R reloads the tab.
    rl, _, e = mcp.call("open_window", app=app, url=env["URL"] + "reload.html", screenshot=False)
    n0 = int(re.search(r"reload status: load (\d+)", rl).group(1))
    r, _, e = mcp.call("press_key", app=app, key="cmd+r")
    check("press_key cmd+r reloads the page and says so", not e and "Reloaded the page" in r and "The page is now: Bench Reload" in r and f"reload status: load {n0 + 1}" in r, r[:400])

    # Downloads: told when one starts and where it went.
    import glob
    before = set(glob.glob(os.path.join(env["DOWNLOADS"], "anycu-bench-download*")))
    dl, _, e = mcp.call("open_window", app=app, url=env["URL"] + "download.html", screenshot=False)
    r, _, e = mcp.call("click", app=app, element_index=ref(dl, r'link "Download the sample file"'))
    made = set(glob.glob(os.path.join(env["DOWNLOADS"], "anycu-bench-download*"))) - before
    check("a click that downloads: the agent is told", not e and "anycu-bench-download.txt" in r and ("A download started" in r or "Downloaded" in r), r[:500])
    check("…and where it went, with a warning not to run it", "Downloaded anycu-bench-download.txt to the user's Downloads folder" in r and "without asking the user" in r, r[:500])
    check("…the file is there", len(made) == 1 and ".txt" in r, f"{made} {r[:500]}")
    for f in made:
        os.remove(f)

    # Closing an agent's tabs at the end of its task (turn end), and the preview's button.
    dev_dir = os.path.dirname(log)
    def core(cmd, wait=5):
        for f in ("dev-command.out", "dev-command.json"):
            if os.path.exists(os.path.join(dev_dir, f)):
                os.remove(os.path.join(dev_dir, f))
        # Renamed into place: the app takes the file the moment it is there, half written too.
        tmp = os.path.join(dev_dir, "dev-command.tmp")
        with open(tmp, "w") as f:
            json.dump(cmd, f)
        os.rename(tmp, os.path.join(dev_dir, "dev-command.json"))
        t0 = time.time()
        while time.time() - t0 < wait:
            if os.path.exists(os.path.join(dev_dir, "dev-command.out")):
                try:
                    return json.load(open(os.path.join(dev_dir, "dev-command.out")))
                except ValueError:
                    pass  # still being written
            time.sleep(0.1)
        return {}
    # A drag is judged at both ends, and both are looked at again after the user's answer.
    mv, _, e = mcp.call("open_window", app=app, url=env["URL"] + "moves.html", screenshot=False)
    buy, tray = ref(mv, r'button "Buy now"'), ref(mv, r'(?:img|image) "Tray"')
    asked = approvals()
    r, _, e = mcp.call("drag", app=app, from_element_index=tray, to_x=5000, to_y=5000)
    check("a drag to where nothing answers asks", approvals() == asked + 1, r[:300] + open(log).read()[-300:])
    slow = core({"cmd": "slow_answers"}).get("ok")
    mcp.call("click", app=app, element_index=ref(mv, r'button "Swap soon"'))
    r, _, e = mcp.call("drag", app=app, from_element_index=buy, to_element_index=tray)
    core({"cmd": "quick_answers"})
    s, _, _ = mcp.call("get_app_state", app=app, full=True, screenshot=False)
    check("a drag whose end changed while the approval waited is not sent",
          slow and e and "The page changed under that point" in r and "moves status: ready" in s and "Late tray" in s, f"slow answers: {slow}. " + r[:300] + s[:500])
    # A frame of a blocked site is covered whole in the agent's picture. (Sizes in points; a cover is 2 larger on each side.)
    s, _, _ = mcp.call("open_window", app=app, url=env["URL"] + "index.html?places", screenshot=False)
    # (A page that isn't in front runs its timers once a second.)
    t0 = time.time()
    while True:
        s, im, _ = mcp.call("get_app_state", app=app, full=True)
        if "places: " in s or time.time() - t0 > 5:
            break
        time.sleep(0.2)
    scale = C.pixels(im[0], "extension-scale")[0] / int(re.search(r"places: ([-\d ]+)", s).group(1).split()[8])
    def frame_covers(name, page):
        """The covers in the picture of a page with a frame of blocked.localhost: (their sizes, the page's rows)."""
        s, _, _ = mcp.call("open_window", app=app, url=env["URL"] + page, screenshot=False)
        time.sleep(0.5)
        s, im, _ = mcp.call("get_app_state", app=app, full=True)
        return ([b[2:] for b in C.greys(C.pixels(im[0], name), 0)] if len(im) == 1 else f"{len(im)} pictures"), s
    def one(found, w, h):
        return len(found) == 1 and C.same_box(found[0], (w * scale, h * scale))
    page = "frames.html?host=blocked.localhost"
    s, im, _ = new_frame
    found = [b[2:] for b in C.greys(C.pixels(im[0], "extension-frame-new"), 0)] if len(im) == 1 else f"{len(im)} pictures"
    check("a frame of a site that is merely new shows in the picture, with only its password field covered", "its site is new" in s and one(found, 175, 25), f"{found} {s[:900]}")
    found, s = frame_covers("extension-frame-allowed", page)
    check("…and so does an allowed one", "Frame button" in s and one(found, 175, 25), f"{found} {s[:900]}")
    check("a site is blocked", core({"cmd": "block_site"}).get("ok"))
    found, s = frame_covers("extension-frame-blocked", page)
    check("…once its site is blocked the whole frame is covered, and nothing else", one(found, 424, 204), f"{found} {s[:900]}")
    check("…its text is in no row, the page's is", "Frame button" not in s and "framed status" not in s and "frames status: ready" in s, s[:900])
    found, s = frame_covers("extension-frame-shadow", page + "&shadow=1")
    # (The page's style doesn't reach in there: a frame is 300x150 by default.)
    check("…also in a shadow root", one(found, 304, 154), f"{found} {s[:900]}")
    # A blocked subdomain in a page of the same site: Chrome draws both in one process, so the frame has no session of its own.
    check("a subdomain is blocked", core({"cmd": "block_site", "site": "mail.same.localhost"}).get("ok"))
    outer = env["URL"].replace("127.0.0.1", "shop.same.localhost") + "frames.html?host="
    # (First beside one that isn't blocked: what the same steps do there, else the refusals below prove nothing.)
    s, _, _ = mcp.call("open_window", app=app, url=outer + "news.same.localhost", screenshot=False)
    r, _, e = mcp.call("click", app=app, x=60, y=240)
    check("a click in a frame of another subdomain that isn't blocked goes through", not e, r[:400])
    r, _, e = mcp.call("click", app=app, element_index=ref(s, r'button "Focus the other frame"'))
    r, _, e = mcp.call("press_key", app=app, key="tab")
    check("…and so does a key while the focus is in it", not e, r[:400])
    s, im, _ = mcp.call("open_window", app=app, url=outer + "mail.same.localhost", screenshot=False)
    time.sleep(0.5)
    s, im, _ = mcp.call("get_app_state", app=app, full=True)
    found = [b[2:] for b in C.greys(C.pixels(im[0], "extension-subdomain"), 0)] if len(im) == 1 else f"{len(im)} pictures"
    check("a blocked subdomain's frame in a page of the same site: covered whole", one(found, 424, 204), f"{found} {s[:900]}")
    check("…one row stands for it, and nothing of it is read", "its site is blocked in AnyCU" in s and "Frame button" not in s and "framed status" not in s
          and "frames status: ready" in s, s[:900])
    no = "mail.same.localhost is blocked in AnyCU"
    r, _, e = mcp.call("click", app=app, x=60, y=240)
    check("…a click in it is refused", e and no in r and "Nothing was done" in r, r[:400])
    r, _, e = mcp.call("drag", app=app, from_element_index=ref(s, r'button "Page button"'), to_x=60, to_y=240)
    check("…and a drag into it", e and no in r and "Nothing was done" in r, r[:400])
    r, _, e = mcp.call("click", app=app, element_index=ref(s, r'button "Focus the other frame"'))
    check("…an action that moves the focus into it reads nothing there", "Frame button" not in r and "framed status" not in r, r[:400])
    r, _, e = mcp.call("press_key", app=app, key="tab")
    check("…and a key while the focus is in it", e and no in r and "Nothing was sent" in r, r[:400])
    r, _, e = mcp.call("click", app=app, element_index=ref(s, r'button "Page button"'), expect_after="frames status: page button")
    check("…the page's own button works", not e and "frames status: page button" in r, r[:400])
    def cleaned_up():
        """How many of this agent's tasks were cleaned up after: its "Task ended" line is the last thing the clean-up writes."""
        return sum(e["agent"] == "E2e Test" and e["summary"].startswith("Task ended")
                   for f in glob.glob(os.path.join(dev_dir, "activity", "*.jsonl")) for e in map(json.loads, open(f)))
    def end_turn():
        """Ends the agent's turn. The task that ended with it, once its clean-up is done (it is "done" before that)."""
        n = cleaned_up()
        subprocess.run([T.BRIDGE, "turn-ended"], env={**os.environ, "ANYCU_SOCKET": sock}, timeout=5)
        t0 = time.time()
        while cleaned_up() == n:
            if time.time() - t0 > 10:
                return None
            time.sleep(0.1)
        ts = [t for t in core({"cmd": "state"}).get("tasks", []) if t["agent"] == "E2e Test" and t["state"] == "done"]
        return max(ts, key=lambda t: t["ended"], default=None)
    def look(client):
        o = MCP(T.BRIDGE, client=client, env={"ANYCU_SOCKET": sock})
        try:
            return o.call("open_window", app=app, url=env["URL"] + "page2.html", screenshot=False)[0]
        finally:
            o.close()
    GROUP_E2E = 'in the "E2e Test · AnyCU" group'
    task = end_turn()
    check("the task ended with tabs it opened still open (setting off): counted", task and task.get("tabs_open", 0) >= 1, str(task))
    seen = look("Observer One")
    user_tab = re.search(r'window="tab:(\d+)"\)', seen)
    check("…and the tabs are still there", GROUP_E2E in seen and user_tab, seen[-600:])
    r = core({"cmd": "close_task_tabs", "id": task["id"]}) if task else {}
    check("close_task_tabs closes them", r.get("ok") and r.get("closed", 0) >= 1, str(r))
    seen = look("Observer Two")
    check("…only the agent's own, not the user's tab", GROUP_E2E not in seen and re.search(r'window="tab:%s"\)' % user_tab.group(1), seen) if user_tab else False, seen[-600:])
    task = next((t for t in core({"cmd": "state"}).get("tasks", []) if t["id"] == task["id"]), {}) if task else {}
    check("…and the preview's count is cleared", task.get("tabs_open", 0) == 0, str(task))
    # With the setting on, the turn's end closes them by itself.
    check("setting turned on", core({"cmd": "close_tabs_at_end"}).get("ok"))
    n, _, e = mcp.call("open_window", app=app, url=env["URL"] + "form.html", screenshot=False)
    if user_tab:
        mcp.call("get_app_state", app=app, window=f"tab:{user_tab.group(1)}", screenshot=False)
    task = end_turn()
    check("setting on: nothing left to close at the end", task and task.get("tabs_open", 1) == 0, str(task))
    seen = look("Observer Three")
    check("…the agent's tabs are gone, the user's tab it worked in is not", GROUP_E2E not in seen and user_tab and re.search(r'window="tab:%s"\)' % user_tab.group(1), seen), seen[-600:])
    # browsers.tabs_in = own_window: a minimized window of the agent's own, one for all its pages. (Tabs still close at the end.)
    check("own window turned on", core({"cmd": "tabs_in_own_window"}).get("ok"))
    n, _, e = mcp.call("open_window", app=app, url=env["URL"] + "form.html", screenshot=False)
    own = mcp.meta().get("tab_window")
    check("own window: the page is in a window of the agent's own", not e and "window of your own" in n and "E2e Test · AnyCU" in n and own and own != users_window, n[:300] + str(mcp.meta()))
    check("…nothing came to the front", T.front_pid() == front, f"{front} -> {T.front_pid()} {who()}")
    r, _, e = mcp.call("type_text", app=app, element_index=ref(n, r'textbox "Comments"'), text="typed while minimized")
    check("…the page takes input while the window is minimized", not e and "typed while minimized" in r, r[:300])
    s, im, _ = mcp.call("get_app_state", app=app, full=True)
    check("…and is pictured", len(im) == 1 and len(im[0]["data"]) > 5000, s[-300:])
    n, _, e = mcp.call("open_window", app=app, url=env["URL"] + "links.html", screenshot=False)
    check("…a second page goes into the same window", not e and mcp.meta().get("tab_window") == own, f"{own} {mcp.meta()}")
    task = end_turn()
    check("…its tabs, and so the window, close at the end (setting on)", task and task.get("tabs_open", 1) == 0, str(task))
    n, _, e = mcp.call("open_window", app=app, url=env["URL"] + "form.html", screenshot=False)
    check("…the next task's page gets a new window", not e and mcp.meta().get("tab_window") not in (None, own, users_window), f"{own} {mcp.meta()}")
    end_turn()
finally:
    mcp.close()
    proc.terminate()
    for p in runtime:
        cmd = subprocess.run(["ps", "-o", "command=", "-p", str(p)], capture_output=True, text=True).stdout
        if "AnyCU --headless" in cmd:
            os.kill(p, 15)
    print(subprocess.run([C.FIXTURE, "stop"], capture_output=True, text=True, env={**os.environ, "ANYCU_CHROME_APP": CFT}).stdout.strip())
print("OK" if ok else "FAILED")
