# How each feature behaves

One section per feature. The rules in a section bind like the
ones in `AGENTS.md`: read the section before you change that feature's code, and change it with the code.

## Browsers
- Which browser: `open_window(url)` without `app` opens the page in the user's default browser, the app macOS opens
  `https` links with (`engine::apps::default_for_web`), when it is a browser AnyCU knows (`policy::is_browser`) that the
  agent may use. Else (a link router, say): the known browser with a window most in front, else one that runs, else
  Safari (`tools::pick_browser`). The result says where it opened and which `app` to use from then on (`pid:N` when two
  running apps have that name). A browser the agent names is used as named. `list_apps` marks the default one.
- Two routes. Chrome with AnyCU's extension connected: every `open_window(url)` and every later call go through the
  extension, to tabs of the agent's own tab group (next section); no setting turns that on. Everything else (Chrome without
  it, Safari, Firefox, Arc…): a window of the agent's own through Accessibility, filmed live for the preview.
- Chrome not running when a page is asked for in it: it is started in the background and its extension gets 4 s to
  connect (`web::start`). If it doesn't, that session keeps to the Accessibility route in that Chrome process, also when
  the extension connects later.
- Browsers, a window of the agent's own: one window per agent. A further `open_window(url)` opens a new tab in the window the session already
  has (its own New Tab button, through Accessibility), unless `browsers.pages_in_tabs` is off or
  `additional=true`.
- That window is closed when the task ends (turn end, quit or Stop; never an idle end), whatever it shows
  (`browsers.close_own_window_at_end`, on; `Engine::close_own_window`), and `open_window` tells the agent so when
  it opens it. It stays open, and the task's end names it (`TaskInfo.left_open`), when the user has a part in it: they
  used it since the agent last read it (the mark of `Engine::watch_touch`; while a task that ended idle still has a window
  the sampler looks every 300 ms), it is the window in front, or it has a tab no action of the agent brought
  (`Engine::see_tabs` counts before and after each action; a tab a page opens later than that counts as someone else's,
  and a browser that lists no tabs counts as one). So does a page that asks before leaving: the question gets Cancel (never Leave; Chrome's is an
  alert of the whole app, so an unanswered one would hold up the user's windows too; with no Cancel known to Accessibility it stays up). One that
  stays is the user's from then on (`Engine::disown`): the agent's next page gets a new window. A
  window the agent didn't open is never closed. Check: `tabs`.
- `open_window(url)` returns once the page itself is there (`browser::PAGE_WAIT`, 4 s at most), not when the tab's blank or
  new-tab page has stopped changing: an action sent before that goes to the page being left. When the page isn't there by
  then (slow, a download, or it can't be read) the result says so.
- An address put in the address bar is read back before Return (`Engine::same_in_bar`), for the address
  `open_window` loads in a new tab and for an agent's own `set_value` or `type_text` there: Chrome completes
  inline ("…/do" becomes "…/download.html", the added part selected), and Return would open an address nobody gave
  and no rule judged. A completion is deleted once, with the Delete key; if the bar then still holds anything but
  the text given, no Return is sent and the call says what it holds. The bar may leave out only `https://`, `www.`
  and the slash after a bare host (`typing::bar_holds`). Chromium browsers only: in Safari and Firefox, whose bars
  weren't tested, nothing is read back. A window opened from the command line types nothing. Check: `test_chrome.py` `completed`.
  `paste` isn't read back: Chrome doesn't complete pasted text, and a Return after a paste there loads nothing (still
  so, Chrome 159, 2026-12-24).
- Chrome's new-tab page can take the keyboard at any moment while it loads. When it does so just as Return goes out, Return
  goes into that page and nothing loads (about 1 of 20 tabs, measured). So `open_window` looks at the bar afterwards: an address
  the browser has taken is shown without its scheme. If the bar still holds the whole address after 0.6 s, without the
  keyboard focus, and the tab still shows its new-tab page, the address is sent once more. In a browser that is set to show
  whole addresses that can't be told, and nothing is sent twice: a link that works only once must not be opened twice.
- A browser window that gives Accessibility no page (still loading, crashed, not drawn) is never shown as an empty
  one: `get_app_state`, a `find` without a match and a `wait_for` that runs out say that the page can't be read right
  now, and `wait_for(gone=true)` doesn't count it as gone (`Ctx::no_page`). Check: `test_chrome.py` `two_windows`.
- A control on a page that shows only while the pointer is over its row (a sidebar's "Start new chat in <project>") is
  refused as covered when it is clicked by element_index, and the refusal names what is there. A hover can't show it: a
  `mouseMoved` posted to a background Chrome window never reaches the page, with the window key or not (tried
  2026-12-24: the page logged no mouse event in 2 s, though it got the press of a posted click). On the extension route one hover does. Check:
  `test_chrome.py` `overlay`.
- Text for a field on a page needs a click on it first. Only when something covers the field (`EngineError::Covered`:
  something on top, or a control inside it where the click would land) is it asked to take the focus through
  Accessibility instead (`typing::may_focus_instead`), and then it must still show the same thing before a key goes out
  (`pointer::unchanged`). After any other refusal nothing is typed.
- A covered Chromium window counts as hidden: the page stops drawing, lazy sections never load, screenshots go
  blank (fixture `fixtures/web/lazy.html`). A browser window `open_window` created is therefore parked with 2 pt on
  screen in a screen corner (`Engine::keep_drawing`; a window in front leaves its rounded corner open). Each window
  keeps one corner for as long as it is parked and is put back only when the task ends and leaves it open
  (`Engine::unpark`): never move it at an idle end or between corners while the agent works (it jumps across the
  screen), and never decide from the window list (it can't tell an opaque window from AnyCU's own clear
  overlay). Setting `browsers.keep_windows_drawing` (`ANYCU_KEEP_DRAWING=0` for tests). Never move a
  window the agent didn't open. AXRaise does not lift a window above another app's windows.
- A Chromium or Electron window that isn't showing (the user is in a full-screen app or on another desktop, or it is
  minimized or its app hidden; `engine/src/unseen.rs`, by the window server's answer, `input::on_screen`): Chrome counts its
  page as hidden. Behind a full-screen app or on another desktop the page still takes the agent's clicks and keys, but
  Chrome draws nothing and reports no change of the page to Accessibility until an accessibility action is sent to it. Reading
  attributes isn't one. (Measured on 2026-12-26 with Chrome 158 on macOS 27.3.1: behind a full-screen app, minimized, and with
  the app hidden. A window covered only by another app's window stayed visible.) So AnyCU sends one before each read, and every 25 ms while a call runs (every 150 ms after 2 s):
  `AXScrollToVisible` on the outermost page. It is the one request found that changes nothing: no scroll, no event, no sign of
  a user. `AXIncrement` and `AXDecrement` count as a click for the page, and setting `AXFocused` causes focus events.
  - There is no picture of such a window; the read says why, and that its rows are current.
  - A frame reports only after an action inside it, and `AXScrollToVisible` there would scroll the page around it. So frames are
    listed as they were, the read says so, and an action on something in a frame is refused before any input (`not_held`).
  - A scroll is refused before any input (`unseen::no_scroll`). Chrome keeps a scroll that is posted to a hidden page and
    applies it only when the window shows again (measured: two scrolls of half a page did nothing, and both were there 30 s
    later, when the window showed). Page Down, `AXScrollDownByPage` and `AXScrollUpByPage` are taken and scroll nothing.
    The refusal says what works instead: the read lists what is out of view too, and an action by element_index brings its
    element into view (`AXScrollToVisible` on the element itself does scroll a hidden page). A list that loads more as it
    is scrolled can't be loaded there.
  - No hit test reaches such a window (the answer is the menu bar's), so what is at a point is looked up in the latest
    read. After an element was scrolled into view the window is therefore read again before that lookup
    (`visible_point`): with the read from before, the click was refused as covered by the page.
  - A minimized window and the windows of a hidden app take no posted input at all, in any app: a click, a key and a
    scroll are dropped, not kept for later (measured with Chrome 158 and with TextEdit, where a click on the ruler's
    "bold" changed nothing in either state and nothing arrived when the window was back). In Chrome no field takes the
    keyboard there either. So whatever needs posted input is refused before anything goes out, with the state and the
    way back: "This window is minimized: no click, scroll or key reaches it there…" (`unseen::takes_input`, `put_away`:
    `AXMinimized` of the window, `AXHidden` of the app). What goes through Accessibility is not refused: the read, which is
    current by the same request and says what can't be done, and `set_value` (measured: the page got the text, with
    its input and change events). When the window is back, it takes a click again.
  - The window server's answer for one window (`kCGWindowListOptionIncludingWindow`) is an empty list for a minimized
    window and for a hidden app's windows (measured). That read as "can't tell", so as showing: such a window was read as it
    was when it went away, a picture of it went out, and a click on it was reported as done, with "No change was
    detected". `input::on_screen` now looks such a window up in the list of all windows (about 3 ms for 150 of them),
    which has it as not on the screen.
  - Nothing of this happens while the window shows. When the window server knows no such window, it counts as showing.
  - Check: `tests/e2e/test_unseen.py`.
- An element scrolled out of the visible part of its page is reported by Chromium as a strip on the page's nearest edge,
  whether the window shows or not (measured with Chrome 158: above the visible part, 1 pt high on the top edge; below it,
  0 pt high on the bottom edge). The strip on the top edge lies on the page, so it counted as visible: in a window that
  shows the click was refused ("something else is on top"), and in one that doesn't show it went to whatever is on the
  page's top edge. Such a strip now counts as out of view (`pointer::clipped_away`), and the element is scrolled into
  view first. A real element 1 pt thick on a page's edge is taken for one too, and refused as out of view.
- A browser that brings itself forward while the user is in a full-screen app. Chrome does so when it opens a window (asked
  from its command line or by its menu, alike), when a tab is opened in the agent's window and when an address is loaded
  there; a click or typed text inside a page doesn't. macOS then leaves the user's full-screen app for the desktop that has
  the browser's window. Measured from the user's own full-screen window (Chrome 158, macOS 27.3.1), in ms after
  `open_window` began: 300, their app is no longer active; 680, their window has left the screen; 1140, their app is
  frontmost again (the front guard) but macOS is still on the desktop, and by itself it stays there. So the guard then
  sets `AXMain` on the window they were in (`session::ask_for_window`): their window has the keyboard at 1260 and is back
  on the screen at 1620. A page opened as a tab of the agent's window did all of this twice in 3.3 s, once for the tab and
  once for the address.
  - That one request is all that is ever done to a window of the user's; it is never moved. At most three requests, 0.8 s
    apart (one took about 0.5 s to work). None when their window is minimized, when they clicked in the second before (the
    guard's rule: they went there themselves, and a link they clicked may be what opened the browser), or when their
    windows left the screen more than 2 s after the browser came forward.
  - Giving the front back sooner doesn't stop macOS: with the menu command the user's app was active again after 0.43 s, and
    at 0.69 s the desktop showed all the same.
  - While the desktop shows, a key the user types can go to the browser's new window.
  - `open_window` waits for the guard (up to 2.5 s) and says what was seen: the user was brought back to their own window,
    only the front was given back, or it couldn't be confirmed where they are. "The user's window kept the keyboard and
    stays on top" is said only when the browser never came forward. The guard judges late here: while macOS changes the
    desktop, the window in front is still the user's, and which app is active reaches AnyCU late, so nothing counts as
    stolen until about 0.9 s. (On GitHub's Macs, 2026-12-28, it reached AnyCU about 0.4 s late after an action that
    failed halfway, and Chrome was in front that long: a limit the README names.) The result therefore never says "stays on top" before a browser's window is 0.9 s old, nor
    while the window server shows otherwise: the user's windows off the screen, or a window of the agent's app in front
    (`FrontGuard::place`).
  - On the extension route none of this happens (measured once, by hand): a page opened as a tab of the agent's group
    doesn't bring Chrome forward, and the user's full-screen window never left the screen.
  - The user's own browser in full screen, with the agent's window in the same app and no extension (measured, Chrome 158,
    macOS 27.3.1). No front guard runs there: the user's app never loses the front.
    - `open_window` from their full-screen window: the new window is there after about 430 ms, theirs has left the screen
      at about 625 ms and doesn't come back, and the app's main and focused window is the agent's. The result had said
      "the user's window kept the keyboard and stays on top". Now `open_window` watches the window they were in
      (`session::back_in_view`, when that window reports `AXFullScreen`) and sets `AXMain` on it, by the guard's rules; they
      were back after about half a second, and the result says that they were out of their window for a moment. It watches
      until 1.5 s after the browser was asked, and for 2.5 s at most: a window Chrome brings forward after the call has
      ended is not seen.
    - With the agent's window already on a desktop: a read, `set_value`, `type_text` into a named field (it is set through
      Accessibility there) and a click that goes out as an accessibility press leave the user in their window. Whatever
      borrows the keyboard doesn't: one key for the agent's window made it the app's key window, macOS went to its desktop
      about 0.8 s later and stayed, although the focus was given back. So in the app the user is in, a borrow for a window
      that isn't on the screen is refused before any input (`typing::borrow_key`, `would_move_user`: keys, and a click,
      drag or scroll by pointer): "The user is in another Google Chrome window, and yours is on a desktop that isn't
      showing…", with what still works and two ways on (the user brings the window to the desktop they are on, or the page
      opens in another browser). The rule asks only whether the agent's window is on the screen, so it also holds for a user
      in a normal window on another desktop than the agent's, which was not measured by itself.
    - A button or link of a page gets a real click everywhere else (Chromium takes an accessibility press on a link as a
      click without a user's gesture). Here it is pressed through Accessibility instead of being refused
      (`pointer.rs`, `pressed_instead`), and the result says so: "Pressed through Accessibility, not with a pointer
      click…". Measured: a form's button submitted the form and a link was followed, and the user stayed in their window.
      What such a press can't do is said too: a page that waits for a real mouse click doesn't react, and a link that
      opens a new tab isn't followed. A text field is not pressed this way: `type_text` into it by name works.
    - When the app in front can't be told, `open_window` says nothing about the user's place.
  - Not measured: Safari and other browsers, and macOS's "chosen apps" mode, where the request goes to an app AnyCU may not
    be allowed to use. Check: `tests/e2e/test_unseen.py`.

- Websites (`web::site_ok`): agents may use any website unless the user blocked it (`browsers.blocked_sites`:
  refused in every mode, before anything opens, and it wins over the allowed list; "example.com" covers its
  subdomains). `browsers.ask_new_sites` (off) asks before each new site; "Always allow" adds it to
  `browsers.allowed_sites`. Files on this Mac (`file:` addresses, bare paths) are no website: they ask whatever that
  switch or the autonomy says, until "Always allow" (the entry "files on this Mac" covers every file) or once per
  session. While a site is blocked, a name with non-ASCII letters is refused with a hint to write its `xn--` form,
  the form Settings keeps. On the Accessibility route the address judged is the one the window shows
  (`Engine::page_urls`: the web areas of the bound window; a sheet counts as the page it is on), before every action
  and again after `get_app_state`, `open_window`, `find`, `wait_for` and each action, before anything read goes back
  (`web::page_urls`, `web::pages_ok`). A refusal after an action says only that the input was sent. The browser's own
  pages (new tab, settings) pass; of `about:` pages only the ones listed in `web::browser_page`, and Firefox's reader
  view (`about:reader?url=…`) is judged as the address inside it. No address after one second: withheld. With nothing
  blocked and the question off no address is read from the app: only files on this Mac are judged, by the pages in the
  latest read (`Engine::read_pages`; a `find` inside one element adds to its pages), so before an action a page that
  opened since then is not seen yet. On purpose: the read after the action is judged before its rows go back, so nothing
  of a file is shown unasked, and the default settings cost no extra Accessibility call per action. An address that
  can't be judged but holds `file:` once decoded counts as a file on this Mac. The one exception: a page without an
  address in that read is asked for it again, for up to one second; still without one, it passes. Frames of another site inside a page:
  while a site is blocked, a frame of a blocked one (or one whose address can't be read) is left out of every read
  (`get_app_state`, `find`, `wait_for`, the rows after an action, a collected scroll), with one row in its place,
  `Frame (not read: its site is blocked in AnyCU)`, and an action on an element in it, a click, scroll or drag by x,y
  that hits it, and keys while the focus is in it are refused before any input (`web::frame_rule`, handed to the engine
  by `Engine::set_frame_rule`; `ax::held`, `pointer::point_not_held`). In every picture
  for an agent the frame is covered whole, as a password field is (Hand-offs, Pictures for agents): `state::covers`. A page
  read only in part is walked once more for frames alone (`ax::inner_frames`, 2.5 s at most; not all of it reached: no
  picture). A frame of a merely new website is read and shown. A scroll without a place, or by an
  element that isn't in the frame, goes to the middle of the window or element, whatever is there: refusing it would keep
  every page with a blocked frame in its middle from being scrolled. New websites are not asked about for frames on this route (the extension route
  leaves those out too).
- What was checked is checked again right before the input, because an approval can wait for minutes. With a website rule
  in use (something blocked, or the new-website question on) the window's pages are judged once more next to the last
  pause, stop and lock checks, and before each step of a collected scroll (`web::pages_still_ok`): a page this session may
  not use as it is means nothing is sent, "The page in this window changed since it was checked…". It never asks: only
  the check before the action does. With no website rule in use nothing is read for it (see above). A payment card names the
  website, so after a yes to one the site is read again first, rule or not: "The page is no longer on <site>…", which never
  says where the page went.

## Chrome extension
- Where the agent's tab group is (`browsers.tabs_in`): `my_window` (default), in the window the user last used, not
  shown, so the user's tab stays in front; or `own_window`, in a normal Chrome window of the agent's own, one for each
  agent, created minimized (`OWN_WINDOW` in `background.js`, the one place that says so) and reused for its further
  pages. The extension knows it by asking Chrome each time: the window in which every tab is of the agent's group
  (`ownGroup`); once the user puts a tab of theirs in it, the agent's next page gets a new window. A click on the preview
  brings the tab up in either (`show`), out of the Dock too. When the last of its tabs closes, Chrome closes the window.
  With no usable window of the user's (none open, only minimized ones) in `my_window`, the Accessibility route opens one.
- A background tab has no window to film: the runtime asks Chrome for a picture 4 times a second while the task runs
  (`web::show`, command `tab_picture`, event `tab_picture`: only the preview redraws), full size and shrunk in AnyCU: a
  scaled capture resizes the real page, which flickers when the user looks at the tab.
- The agent's picture of a tab (`web::covered_places`) has the password fields of the page and of every frame attached to it
  covered, also in frames it doesn't read, and each frame of a blocked website covered whole, by its `<iframe>` element's
  box. Frames in a process of their own come from `frames`, those Chrome draws with the page from `Page.getFrameTree`. The
  extension also lists every frame of the tab however deep (`all`, from `webNavigation.getAllFrames`): one of a blocked site
  among them that wasn't placed (inside a frame of another site), or no list, and no picture goes out. A frame of a merely
  new website shows. The user's preview (`tab_picture`) covers nothing.
- A blocked subdomain in a page of the same site (`mail.example.com` in `example.com`) is drawn in the page's process and has
  no session of its own. `web::held_frames` finds it in `Page.getFrameTree` and asks Chrome for every node in it
  (`DOM.describeNode`, through frames and shadow roots): those leave the page's tree, with one row in their place, and
  input to one of them is refused (`web::not_held`: a click, a scroll by x,y, both ends of a drag, an `element_index`, and keys
  while the focus is in it or in a frame around it, asked again after the user's answer). When the frames can't be read,
  nothing is read or sent. With no website blocked nothing is asked for it.
- With a website rule in use, a point in a frame AnyCU can't look into (a frame of another site inside a frame of another
  site, or an open frame that doesn't say what is under the point) takes no click, scroll by x,y or drag
  (`web::point_gate`): the input would go to a site nobody judged. Keys are refused there with or without a rule
  (`web::focus_gate`).
- What is at a point (`web::node_at`, the one place that asks Chrome): Chrome takes the point of `DOM.getNodeForLocation`
  as a place in the document, while an element's quads, the picture's pixels and `Input.dispatchMouseEvent` are places in
  what shows of it. So the page's scroll position is added first, asked of Chrome (`Page.getLayoutMetrics`), never of the
  page, and of the frame's own session for a point in a frame of another site. Two things rest on it: what an action is
  judged by (`web::hit`), and which session a mouse event is sent to (`web::frame_at`: a frame of another site, or the
  page). Until 2026-12-26 the scroll position was left out, and on a page scrolled by any amount the answer was for the
  place that far up the page: a click by element_index was refused ("Nothing answers at element N's place", or as covered
  by what stood there), a click or drag by x,y was judged by the wrong element or asked about "an unlabeled spot", and a
  click on a button of the page that stood as far below a frame as the page was scrolled went into the frame and was lost,
  with "Clicked" as its result. Measured with Chrome 158 on a page scrolled by 200 px: a click by x,y on "Pay now", 200 px
  below "Plain button", was judged as "Plain button" and went out with no question. Check: `fixtures/web/scrolled.html` in
  the `extension` suite, also inside a frame that is scrolled itself. Not measured: a page the user zoomed by pinching.
- When a frame's own session has no answer for a point inside it, nothing is found there: a click by x,y asks about an
  unlabelled spot, and one by element_index is refused. The `<iframe>` element is never judged in its place: its title is
  the outer page's word for what is inside. With a website rule in use such a point is refused outright, as before
  (`web::point_gate`). No fixture brings a frame to give no answer: this is not shown by a check.
- A drag's start is aimed before its end is brought into view, and that can scroll the page. So what is at the start must
  then still be what was aimed at; otherwise nothing is sent ("What is at the start of this drag is no longer what was
  aimed at…"). Before, the press could land on an element nobody had judged.
- While the user is in a full-screen app (measured once by hand on 2026-12-26, Chrome 158, macOS 27.3.1; no suite has a
  full-screen window on this route): the agent's tab reads as it is now, with a picture, and takes typed text, a scroll
  (at once: nothing is kept for later, as on the Accessibility route) and a click on something out of view.
- Installing it (`ExtensionGuide.swift`; there is no store page): "Set up…" in the onboarding and "Set Up…" in Settings →
  Browsers open `chrome://extensions` in Chrome, as an address for the app (Chrome refuses it as a launch argument), with a
  panel beside Chrome's front window, or in that window's lower right corner when nothing beside it is free. The user turns
  on Developer mode and drags the tile onto the page: it carries the file address of the bundled folder, as a drag from the
  Finder does. The panel closes a second after the extension connects. The clipboard is never touched.
- After an update of the app Chrome would run the extension's old code until its next start. When the extension
  connects, the app compares its bundled `manifest.json` and `background.js` with the copy it kept at the last
  connection (`chrome-extension.loaded` in the state folder); when they differ it keeps the new ones and sends `reload`
  (`chrome.runtime.reload()`, which reads the folder again): once for each change of these files, so at most once for
  each version of the app (`Browser::reload_if_new`). A first connection only keeps the copy.
- Chrome extension (`extension/`, `runtime/src/browser.rs`, `runtime/src/tools/web.rs`): Chrome starts the signed
  bridge as the extension's native messaging host (`anycu-mcp chrome-extension://…`, registered at launch by
  the installed app: `browser::install_host`). The bridge says `Browser {}` on the agent socket; the runtime accepts
  that only from its own bridge started by Google-signed Chrome (dev builds: also a browser in the test scope; a Chrome
  that replaced itself on disk while running still counts, by the kernel's record: `apps::running_signature`), and
  from then on that connection only carries the runtime's requests (`{id, cmd, args}`) and the extension's answers.
  Commands: `open` (a tab in the agent's group, not shown; `own`: in a window of its own), `tabs`, `cdp` (one DevTools command in a tab;
  attaches chrome.debugger and turns on focus emulation, so a tab in the background draws and takes input),
  `chooser` (the file chooser a tab opened since the last call, from `Page.fileChooserOpened`, or `{}`),
  `release` (detach; sent when a task ends). Every call on this route goes to `web.rs` instead of the Accessibility engine: element_index is Chrome's backendNodeId,
  the tree is Chrome's accessibility tree, input is `Input.*`. Rules there: the policy judges the node under the
  pixel by Chrome's own role and name (never by page script: a hit on a node the tree doesn't list, like an icon's
  `<path>`, is judged as its nearest listed ancestor, asked of Chrome with `Accessibility.getPartialAXTree`,
  `web::known`); a control that shows only while the pointer is over its row gets one `mouseMoved` before a click by
  element_index is refused as covered; a password field is detected from its markup (type or autocomplete)
  (`DOM.describeNode`), never typed into, and its dots are not passed on; pause/stop/lock are checked before each
  input (`ready`); a click whose point hits something else refuses; after an action the tab's address is checked
  again (a blocked site is refused, and with the question on a new site asks, before its rows are returned; also when `wait_for` or `expect_after` found what it waited for). `window="tab:<id>"` works in any open tab; another
  `window` value goes back to the Accessibility route. `click(files=[…])` fills the file chooser the click opens, so
  no Mac Open panel: the paths must be absolute, existing regular files (resolved first; in a test scope inside its
  folders), the user is always asked, whatever the tier or autonomy (`Effect` Share with the site as `dest`; the card names the files and the site), Chrome holds the chooser
  back (`Page.setInterceptFileChooserDialog`) and `DOM.setFileInputFiles` fills it; no chooser within 3 s says the
  click went out and no file was given. `perform_secondary_action` takes AXPress only (a click on that element,
  judged like one). JavaScript dialogs (alert, confirm, prompt, beforeunload) stall every CDP call on their tab: the extension turns on `Page.enable` when it attaches, keeps the open one per tab (command `dialog`) and answers a stalled `cdp` call with `{dialogOpen}` at once; `state`, `find`, `wait`, `act` and `settle` report it (type, message as data) and refuse other input, `press_key` Return accepts it (judged like a click on a button named by its message, so "Delete all files permanently?" asks), Escape dismisses it (no approval), `type_text` gives a prompt its answer first (`web::answer_dialog`; check: `extension_check.py`, `fixtures/web/dialogs.html`). Screenshots are taken one at a time (`Web::shots`): the preview's and an agent's together
  disturbed each other. Tabs a page opens (pop-ups, `target=_blank`): the extension adopts a tab whose opener (or `webNavigation` source) is a tab it debugs, groups it with the opener, puts the user's tab back in front, and `opened({tabId})` returns and clears their ids; the action's result names them (`window="tab:<id>"`), they join `Tab.all` (and `Tab.opened` only when their opener is a tab the session itself opened), and a pop-up window's tab is listed too (permission `webNavigation`; a pop-up window still takes the app's focus, which the runtime gives back to the user's app). One tab group per agent: `open({url, group, color, own})`, title "<agent> · AnyCU" (≤ 28 characters), colour the one nearest to the agent's cursor (`web::group_of`, from `colors.rs`: Claude orange, Codex/ChatGPT green, others blue, pink, purple, cyan, red, yellow, green); `tabs()` counts every group whose title ends with "AnyCU" as ours. A drag is hit-tested at both ends before it is judged and again after the last approval, as a click is (`web::unmoved`: another element at either end, nothing is sent); each end is judged by its own name, as on the other route, and one where nothing answers asks as an unlabelled spot, and an end in a frame goes through `web::frame_gate`. Closing: `browsers.close_tabs_at_end` (off) closes the tabs the session itself opened (`Tab.opened`, never one it only switched to) at a turn end, quit or Stop, not at an idle end (`close({tabIds})`, `tasks.rs::clean_up`); otherwise `TaskInfo.tabs_open` counts them and the preview's end state offers "Close its N tabs" (core command `close_task_tabs {id}`; such a task stays listed 30 s, not 2.5). Downloads: `downloads({tabId})` returns Chrome's `Page.downloadWillBegin`/`downloadProgress` events merged by guid; an action's result says a download started and, within 3 s, that it finished; `wait_for(text=<file name>)` waits for it. Cross-origin frames: `Target.setAutoAttach` (flatten) on attach, `frames({tabId})` lists the iframe sessions, `cdp` takes `sessionId` (Chrome 125+); a frame's rows sit under the page's, its element ids are `(k << 24) | backendNodeId` (127 frames, ids < 2^24, else left out), a frame of a site the session may not use yet is not read and never asked about on a look (a page of adverts would ask ten times): it gets one row saying so, and input aimed into it asks for the site (a blocked site: is refused) and is not sent (`web::frame_gate`; once allowed, the next look lists it; keys sent to the page are held back the same way while the keyboard focus is in such a frame, `web::focus_gate`, which asks each frame's own document, in an isolated world so the page's scripts can't answer for it, whether it has the keyboard focus (true on the whole focus chain: nested frames, shadow roots), before every key press, and sends nothing when that can't be read; then the deepest active element must not be a frame or embedded object AnyCU doesn't read; the document the keys go to is always inspected, whatever its `hasFocus()` says, and a focused <iframe> in the page's tree goes through `frame_gate` first), what a session may use in a tab's frames is kept per session (`Tab::frames_key`), never shared between agents in one tab, input goes to the page with page coordinates and text/keys to the frame's session; no frames inside those frames. Re-created nodes (`web::rematch`): an element_index whose node the page replaced (React and friends give it a new backendNodeId) is matched to the one listed element showing what the agent was shown (role, name, nearest listed ancestor's name; kept per session and tab in `Web::given` from every read and result); exactly one is used and the result says so, none or several refuse with the page as it is now, never by position. `select_text`: a selection range in an input or textarea, a DOM Range on the text elsewhere, read back; a password field refuses. `press_key` cmd+r is `Page.reload` (policy check, then `ready`) and reports the page like a navigation. The list of the user's other tabs (titles and addresses marked as data, not instructions) without the tabs of blocked sites (`web::listable`), is given on `open_window`, the session's first read in that browser and `get_app_state(full=true)`; other reads get one line with the count (`web::tab_list`). Settings › Browsers shows "Chrome extension: connected (version X)" from the state's `chrome_extension_version` (the extension's `ping`, asked when it connects). Not done there: frames inside cross-origin frames, ⌘C/⌘X, re-matching `from_element_index`/`to_element_index` of a drag. Check: `tests/e2e/scratch/extension_check.py` (needs Chrome for Testing in
  `$ANYCU_DEV_SCRATCH/parity`; regular Chrome no longer loads extensions from the command line).

## Appshots
- Off unless the user sets a shortcut (`general.appshot_shortcut`, empty by default; no row in the window, set it through
  Import): with it empty there is no menu bar item, `get_app_state("appshot")` is no app, and the bridge's instructions
  don't mention Appshots (`protocol::instructions`, which reads the settings file next to the socket).
- Appshots (`Runtime::take_appshot`, command `appshot`): only the user takes one (that shortcut, or
  the menu bar item). The front window's tree and picture are kept in memory, one at a
  time; never of a blocked app. Agents read it with `get_app_state("appshot")`, under the same rules as a read of
  that app by that agent. Dev hook: `io.github.anycu.dev.do` (action appshot).

## Dock
- Dock (`general.show_in_dock`, on, not a loosening; `app/.../DockPanel.swift`): AnyCU also lives in the Dock and
  ⌘-Tab (activation policy `.regular`; Info.plist keeps LSUIElement, so with it off there is no Dock flash; dev-hook
  instances are always `.accessory`). Reopen (Dock click, Finder, Spotlight) sends the agents' cursors home, hidden, or out again
  (`DockPanel.toggle`, `OverlayController.docked`: a manual, unsaved twin of `preview.cursor_on_windows`, off again
  after a restart; agents keep working, and one that starts while docked shows no cursor), then gives the front back to
  the app that had it. With no cursor out and none docked, or with the Dock cursor off, it opens Settings; with
  "Show in the Dock" off it opens Settings. Pause, Stop and Settings are in the Dock icon's menu.
- The Dock icon is the agent cursor's home (`general.dock_cursor`, on; `general.dock_cursor_keeps_color`, off; neither
  a loosening; shown in Settings only under "Show in the Dock"): when a task first has a window (the agent's first look),
  a cursor-shaped layer in a click-through window leaves from the pointer's exact place in the tile (computed with
  `BrandPath.mark` in make-icon's rect; the tile's frame asked of the Dock through Accessibility, `AXApplicationDockItem`
  with this bundle's `AXURL`, 0.2 s timeout, clamped into the screen so a hidden Dock's cursor rises from the edge), turns
  upright, takes the agent's colour and flies on an arc (`DockMotion.cursor`, `CursorMotion.timing`) to the cursor's
  point, or the window's middle when the agent has only looked; at landing the overlay's `CursorView` takes over in the
  same turn, and a click that came in the air is a normal move from there. When the overlay closes (task end, Stop, the
  agent quits) the cursor flies back from where it is drawn and turns over into the tile. The runtime doesn't wait for
  either flight. While any cursor is out the tile (`NSDockTile.contentView`) shows the real icon with a crater where the
  pointer was; all home: the system icon, or with keeps-colour our copy with the pointer in the last agent's colour
  (white again after launch). No flight (the cursor just appears and disappears, the tile still right): Reduce Motion,
  tile not found, overlay hidden (another Space, full screen), cursors off (when another app's window covers the cursor's point and the preview shows just this task, both
  flights use the point in the preview's live picture, at its scale: `Overlay.seen`, `PreviewController.liveRect`; in the
  deck or the pill the flight still goes to the covered window). Not in the Dock or a dev-hook
  instance: none of this. The tile goes back to the system icon at quit. A dev build started with
  `ANYCU_DEV_TILE_DUMP=<folder>` writes each tile it draws there as a PNG.

## Keep awake
- Keep awake (`general.keep_awake_while_working`, on, not a loosening): while a task is open the app holds one
  `beginActivity([.idleDisplaySleepDisabled, .userInitiated])` token (`Core.updateAwake`, from task and settings
  changes); a sleeping display stops apps drawing what agents read. Ended when the last task closes.

## Text selection, held input, collected scroll
- `select_text{text, prefix, suffix, selection_type: text|cursor_before|cursor_after}` (`engine::locate`, UTF-16 ranges):
  with prefix or suffix exactly one occurrence must match, else it refuses with the count; without them the first is
  used and the result says so; cursor_* leaves an empty selection (checked, and put back like a selection).
- Web text areas take keys, never text through Accessibility: a `<textarea>` can't be told from a rich editor, and
  Chrome ignores `AXSelectedText` in both while it reports success (`RICH_EDIT_ATTRS` in `anycu-ax/src/tree.rs`).
- Held input: `click{duration}`, `press_key{duration}` (seconds, at most 5): judged like a normal press; always a
  posted pointer click or key (no AXPress, row-click, menu or system-panel route: those refuse or are skipped), so
  a held click needs the element visible and on top; never with cmd; both events are made before the press and the
  release always goes out. Pause/stop/lock are checked before the press, not during the hold. Not on the extension
  route (refused). Check: `test_engine.py` (Calculator), `test_chrome.py` `hold` (`fixtures/web/hold.html`).
- `select_text` is verified by the range read back (a web editor's AXSelectedText often reads empty). A web editor
  without keyboard focus ignores the request: it is clicked first, and if the range still doesn't hold the call
  fails. The selection is put back right before the next action's keys or paste go out (`Engine::reselect`), and
  that action refuses if it can't be. Check: `tests/e2e/scratch/edit_check.py` (run by hand against a started Chrome bench).
  ⌘A in a text field is remembered the same way and put back before the next typing, copy or cut, also for text that goes
  in through Accessibility: a click just before can drop the selection a moment later (seen on GitHub's Macs, 2026-12-27).
  Check: `test_faults.py` ("text typed after Select All replaces everything").
- An Open or Save panel takes its keys and clicks through Accessibility also when the focused column is scrolled out of the
  panel (column view, what a new Mac shows): where the hit test says nothing about an element, the elements around it up to
  the sheet are asked (`remote::is_remote`). A click on a file's name in a panel's list selects the file, never puts the
  caret in the name (`remote::takes_text`). Check: `test_chrome.py` ("Escape closes the Open panel").
  ⌘C and ⌘X in a panel's text field set the user's clipboard aside as everywhere else (`Engine::clip_text_end`).
- An agent's own browser window closes at the turn's end also while an alert of macOS is in front: it stays only when a
  reading of the front app is missing or names the browser (`coexist::may_be_front`), not when both name other apps.
- `scroll(collect=true)` scrolls to the end from a fixed screen point and returns the page's text once, in order
  (`tools::scroll_collect`, `Engine::page_text`; fixture `fixtures/web/virtual.html`), with pause/stop/lock checked
  before every scroll. It reads static text only, never a field. **Refused in Finder, before any scroll**: a file's name
  is a field there, so a folder of 800 files gave dates, sizes and kinds for 90 s and not one name (two runs of a real
  model, 2026-12-26). The refusal names `find`, which counts a folder whole in list and icon view. Lists of rows in other apps were not measured.
- **`find` says how many elements match, not how many it lists.** A long list shows only its visible rows, so the
  search reads the others by name, up to `limit` (`finder::rows_matching`), and its first line says so: "rows that aren't
  on screen searched by name". A row on screen matches by every text it shows, a row that isn't by its name alone. In
  Finder's list view the folder on disk gives every name, so the rows past the limit are counted without being read:
  "260 matches", then "… 210 more"; which files are on screen is told by their paths, not by their place in the folder's
  order. In any other list each name has to be read from its row; there the search stops at the limit (or after 4 s) and
  the reply says "At least N matches … but not to the end". "At least" also stands there when the read of the window
  itself was cut short (too large, too deep or a slow app), with that reason. A search by role alone (`role="row"`)
  counts a long list's rows the same way, and leaves out a list whose items are no rows.
  - **A file matches by its name, not by its path** (`session::haystack`). With the whole path, a search for "invoice"
    matched every file on screen in a folder called Invoices. An expectation (`expect_after`, `wait_for`) reads a file the
    same way.
  - **Finder's icon and gallery views give elements only for the items on screen** (macOS 27.3.1: a folder of 800 files
    counts 800 there and hands out the 24 it shows). In an icon view the folder on disk answers for the rest: they are
    counted, and named in a line of their own, "Not on screen, so without an element_index here: …", with the two ways
    to use one (scroll it into view, or switch the window to list view). Only while the folder holds exactly as many
    items as the view counts and everything on screen is in it. A gallery view, and an icon or list view on some Macs
    (GitHub's, 2026-12-28: 802 or 801 items for 800 files), has an empty item at one or both ends: those are not counted
    (`finder::blank_ends`), in the header either, and the folder names the rest there too. Otherwise the first line says that the rows it doesn't show were not searched. Before 2026-12-26
    both views answered "0 matches" for 260 files.
  - **Column view**: a column's items are groups whose own element carries no name, so a match that isn't on screen is
    named in that same line instead of listed, up to `limit`, with "At least". Measured by hand only: a column view names
    no folder, and the test scope refuses a window without one.
  - The view chosen last in any Finder window becomes Finder's default for folders without a view of their own
    (`FXPreferredViewStyle`), so the reply that suggests list view says to choose the old view again afterwards.
  Before 2026-12-26 the reply said "200 matches" for 260 files and nothing more: three runs of real models each spent
  five to twelve calls finding the rest. Checks: `test_finder.py` (list, icon and gallery view, the folder's name); the
  "at least" of other apps' lists, a long grid and the column view have none.

## Typed keys
- **A key that presses a button of an Open or Save panel is a click on that button.** Return presses the panel's default
  button through Accessibility and Escape its Cancel button. `Engine::key_button` says which button that is, and the policy
  judges it as a click on it (`tools::judged_as`): the same questions, the same refusals. Right before the press the engine
  looks again (`Approved::button`): another button, or a panel that opened or closed meanwhile, is judged anew once, then
  refused. When the button can't be told, or has no name, nothing is pressed and the result says so. Escape that closes a
  menu in the panel is a key.
- Where text can't go in through Accessibility, `type_text` posts keys behind a tripwire (`Engine::keys_arrived`): the first
  piece of a line (at most 20 UTF-16 units, one key event) goes out, and the rest only once the piece is seen, within 300 ms.
  Not seen: the keys may have reached the user's window, so nothing more is sent, and the refusal names that piece as what
  went out. It isn't asked in the user's front app (focus borrowed), of a terminal, or of a focus that is no text field.
- Seen means that the field's value changed. For a field without a value (Excel's formula bar: `TextArea desc="Formula Bar.
  D,12"`) one of two things counts instead (`shown_instead`), and the result says where the text shows, never "Verified":
  its description holds the piece once more than right before it was sent; or another text element has the focus, is in the
  agent's window and is no password field, and holds the piece (Excel opens an editor in the cell). One that already had the
  focus must hold it once more than before (`Before`), and proves nothing when its earlier value isn't known. Whole texts only,
  never cut ones.
- After the first piece the focus is judged again, as after a Tab, before the rest goes out.
- A line break or Tab is a key of its own and never part of a piece: the ones after some text wait for the check. Text that
  begins with one sends that key first, when there is nothing yet to check.
- Excel's editor in a cell has neither a window nor a parent. Such an element is in the agent's window only while it has the
  app's keyboard focus and macOS gives the agent's window id for it (`coexist::drawn_in`); no id, another id or an
  attribute that can't be read is a no, and keys are refused. So Return commits the cell the agent edits.
- **An entry in another window (Excel only, `coexist::ONE_ENTRY`).** Excel has one entry for all its workbooks, because a
  formula can point into another one: a click or key in a second workbook goes into the entry or ends it, whoever began it
  (the user, another agent). So while Excel's focus is a text input outside the agent's window (`coexist::entry_elsewhere`;
  one whose window can't be told counts as outside), everything that acts is refused before any input or focus move
  (`Engine::begin_with`) and never tried again by itself; so is `open_window` where it would open a window. Reads, `find`,
  `wait_for` and scrolls go on: a scroll leaves the entry alone. A text input is judged by its role: the grid of a workbook in
  which nothing is entered has a text selection too, and must hold nobody back.
- Kinds of entry seen (the status bar's word): typed into a cell (Enter), F2 or a double click (Edit) and pointing at a cell
  (Point) have the focus on the editor in the cell; one through the formula bar (Edit) has it on the formula bar, which has
  a parent and a window.
- With a second workbook open, Excel ends an entry in a cell as soon as AnyCU gives the keyboard back to the window that
  had it (an unfinished formula stays open); a second `type_text` then replaces the first. The result of `type_text` says so when the
  focus is back in that other window. So a cell's whole content goes in one call, then Return or Tab.
- Excel's alerts (a formula with a typo) are windows of their own without a title. The call that raised one reports the new
  dialog and its window id; the agent goes there with `get_app_state(window=<id>)` and presses its button. A second alert can
  follow, and the cell can be open again afterwards. While one is up, keys are refused and clicks in the workbooks change nothing.
- Names are compared with straight and typographic quotes alike (`expect`, `expect_after`, `expect_gone`, `find`,
  `wait_for`; the policy's word lists too): "Don't Save" is "Don’t Save".

## Agent cursor
- On windows only the agent's cursor is drawn (`preview.cursor_on_windows`, on by default; off: nothing): the
  AnyCU Cursor (`BrandPath.cursor`) in that agent's colour (`Theme.agentColor`: Claude and Codex their own, others
  the next of a fixed list), a little see-through; its name shows while the user's pointer is over it. It moves *before* the input: the
  runtime emits `Event::Target {before: true, travel_ms}` and waits `travel_ms` (0 under 10 pt, else 160 + 0.3 d ms, at
  most 400; 0 headless, with the cursor off or in a new window), then checks pause/stop/lock and sends the input; the
  app draws it with Core Animation (`CursorView`, `CursorMotion`: curved path, a lean on short hops, a press for a
  click, while it waits a slow float about its place (`preview.cursor_idle`: float, the default, 3 pt up and back
  over 2.4 s, upright; rock, a turn about the tip and back; or still), dimmer and still when paused) so the render server animates and the app's idle
  CPU stays flat; Reduce Motion cross-fades instead. Its shape (`BrandPath.unit`) follows one
  rule, every measure the length over a power of φ: a 60° tip (upright left edge when tilted 30°, symmetric pointing
  down in the icon), corners and notch depth length/φ⁴, the notch's curve and the icon's dot length/φ³, the icon's gap
  length/φ⁴, the white edge length/φ⁵ (2 pt at 22 pt). At its point it plays the input (`Event::Target.gesture`,
  `CursorView.play`): one press for a click, two for a double click, a press with a turn to the right for a right click,
  held down for a held click, a nudge the way a scroll goes (a scroll with no point of its own: where the cursor is);
  nothing under Reduce Motion. A glow in the agent's colour surrounds it (`preview.cursor_glow`, on;
  `cursor_glow_color` "#RRGGBB" for one colour for all, empty = the agent's; `cursor_glow_breathes`, on: it dims and
  brightens over 2.4 s while the agent is not paused; none a loosening): the layer's own shadow in that colour, so it
  costs no CPU; not drawn on the Dock flight or on a background tab's picture. With the Dock cursor (see Dock) it
  first flies out of the Dock icon and shows at the window's middle until the first point, and flies back at the end. The overlay
  takes no mouse events. It is one click-through window exactly as big as its target (clipped to it, no pad), ordered
  directly above it, `.moveToActiveSpace`: covered by whatever covers the target, on the target's Space only. An AXObserver on
  the target's app (`Overlay.observe`; main/focused window changed, activated, moved, resized, minimized, set up off the
  main thread, 0.2 s messaging timeout) and the overlay's occlusion state call `track()` at once and again after 30,
  80 and 150 ms (the window server's list can lag the notification); a failure to observe leaves the tick as it was. Each
  0.2 s tick (only while a task is open) reads the window server's on-screen list once and re-orders only when the
  overlay is not directly above the target, and not again when only the same windows of the target's own app are still
  between them (macOS keeps its sharing badge directly on a captured window, so the overlay was put back on every tick,
  without end); app activation re-checks at once, a Space change hides it until a tick
  sees the target on screen. The cursor is kept as a place in the target window, so it moves with it; no glide on
  a re-show or a new window. No level above normal (a raise only happens when the target is not yet in front, and
  it would show over other apps' windows). The overlay is named `AnyCU cursor <window id>`: the preview's
  stream includes it (`WindowGroups.children`), so a filmed window shows the cursor and the preview draws none
  (only the background-tab picture has one drawn). Never on screen in an app's full-screen Space unless that
  window is the target. Windows, menus and Settings use plain macOS colours: no tint of our own. The menu bar item
  opens a plain `NSMenu` (`MenuBar.swift`), not a pop-over.

## Long texts in a read
- Every text is read in full (`tree::FULL_TEXT`; the extension route too), so `find`, `wait_for`, `expect`, the rules
  and an element's identity go by all of it. (What an unnamed field holds is no name: the rules get its first 120 characters.)
  A static text is cut only for the agent, once, as the last step of
  every tool call (`tools::call`, `tools/brief.rs`): whatever judges or hides a text has done so by then, and one page
  reads the same in a read, an action's rows, `wait_for` and `batch`.
- Only the text of a `StaticText` is cut, never its row: longer than 160 characters, it shows about its first 60, up to
  the end of a word, and "… +N characters". Controls, links, headings, fields and their values are never cut here: their
  row is written with 120 characters of each (`anycu_ax::line`; 300 on the extension route). In the reply of a `find` or `wait_for` for a text, a long text that holds it shows about 600 characters around it.
- A cut made before the redaction (a row's names, a name or typed text in a sentence, a tab's title) can't leave half a
  secret, which the redaction wouldn't know: every such cut goes through `anycu_ax::cut` or `cut_start`, which ask the policy
  about the whole text (`keep_whole`, `policy::secret_at`) and write `[redacted]` for a secret at the cut, also with
  "Hide secrets from agents" off. Never shorten a text another way.
- Which rows are texts is told by AnyCU's own characters, never by what a page says: a line of rows starts with one, and
  no text in a row holds a double quote or a line break (`anycu_ax::clean`, `web::clip` make them ' and a space). A row
  inside a sentence is cut where the sentence is written.
- The reply's last line then says once how many are cut and what reads the rest: `find(text=…)` or
  `scroll(collect=true)`. A change past the cut still lists the row as changed, though its shown part looks the same.
  The activity log gets the cut text, after its secrets are hidden (`Runtime::log_entry`). An Appshot is
  cut too, and says it holds no more. The text of `scroll(collect=true)` is the page's own, no rows: it is never cut.
- Not for a page of many short texts (`fixtures/web/big.html`): only the element budget bounds that. Efficient mode is
  separate: it leaves out pictures and lists fewer elements. Checks: `test_chrome.py` `article`
  (`fixtures/web/article.html`).

## Efficient mode
- `advanced.efficient_mode`: a screenshot only when the call passes screenshot=true, trees capped at 600 elements.
  Each task counts about how many tokens its replies cost (`TaskInfo.tokens`; text/4, a picture by its edge), shown
  when the task ends and in its Activity line.

## Permissions pending and bridge version
- **Three states of control** (`anycu_ax::access`): none, chosen apps only, all apps. Chosen apps exist from macOS 27.3,
  where the pane is "System & App Protection Override" (before: "Accessibility", all or nothing). "Chosen" is a complete
  setup: nothing treats it as missing. The state the app reads has `permissions.accessibility` (any access) and
  `permissions.control` (`none`, `chosen`, `all`). The two 27.3 constants are looked up at run time.
- **A change while AnyCU runs** (`runtime/src/permissions.rs`): on 27.3 a running process can keep its old answer, so after
  each change (tccd's notification `com.apple.tcc.access.changed`, or this process's own answer changing) a new copy of the
  program answers instead (`AnyCU --check-access`, about 20 ms, the answer is its exit code). While the guide is open, and
  when a tool finds no access, it is asked every time. The main thread never waits for it: it gets the last answer.
- **When the app asks** (`Core.watchPermissions`): on a cause, not on a clock. At launch, on tccd's notification (it comes for any
  app's permission), when AnyCU becomes active, when Settings or the setup window opens, when the first task starts, and
  when the screen is locked or unlocked. Every 2 s only while a permission is missing or one of those windows is open. A
  permission taken away in the middle of a task without any of these shows in the task's next call, which fails and says so.
- **Screen Recording counts when capture works**: macOS says yes (or other apps' window titles show, which follows a grant
  at once) and ScreenCaptureKit really answers. The probe never runs without one of the two, because it could bring up
  macOS's prompt. It is repeated only after a change, or 5 s after a failure.
- **No access**: every tool but `list_apps` answers with one fixed message naming the pane this macOS has ("…is still
  pending… Call this tool again in a few seconds; don't end your turn yet."; macOS is asked once,
  `tools::permissions_pending`). From 27.3 macOS shows no prompt, so the message points to AnyCU's Settings → General.
  Screen Recording alone never stops a tool.
- **Chosen apps only**: tools work in the apps macOS allows. In another one the first real Accessibility call fails
  (`kAXErrorAPIDisabled`), and the call ends there with `EngineError::NotAllowed` ("macOS doesn't let AnyCU use <app>…
  Nothing was done."; an app AnyCU had to start for the call is named as opened). Never check first instead: that call is
  what brings up macOS's own alert for an app set to "Ask First". `list_apps` says once that macOS limits AnyCU and marks
  the apps it can't use. Blocked apps are refused before that and still read "app not found".
- Next to the user, an app in front that no agent works in is never asked anything through Accessibility
  (`sample_touch`): the call would fail, or bring up macOS's alert while they type.
- **The guide** (`PermissionGuide.swift`; its names, links and steps come from `permissions::guide`, in macOS's own words,
  English only; each row also has a short `name`, "Control your apps" or "Record your screen", which only the onboarding
  shows). Settings → General uses `PermissionRow`; the onboarding draws rows of its own (see Onboarding) and shares the
  click, the panel and the steps (`PermissionHelper`). In Settings each permission shows Needed, Allowed for chosen apps or
  Allowed, and "Open System Settings". That click asks macOS (27.3: the all-apps request, meant to list AnyCU under
  "Recently Requested"), opens the pane, and shows the steps in the row and in a small panel beside the System Settings
  window. The panel takes no focus, never covers that window or a macOS dialog (it hides when nothing is free, and while
  the user is in another app), and closes when the permission is there; then AnyCU's window comes back, except after
  choosing apps (the user may be adding more).
  - macOS 27.3 and later: + → AnyCU → Override System Protections → OK five times → Allow System & App Protection Override
    → password. The row says beforehand why macOS warns, and offers Choose Apps. With chosen apps only, the steps are how
    to add an app or allow all.
  - Before 27.3: macOS's prompt, then the switch in the list.
  - Screen Recording, all versions: the switch in the upper list; "Later" when macOS offers "Quit & Reopen". If it still
    says Needed, the row has "Quit and Reopen AnyCU".
- The socket `Hello` carries `PROTO` (both ways, default 0). A bridge of another version, or one whose file an update
  replaced (its signature can't be checked any more; once the old app is deleted macOS gives no path for it either, and a
  running program without a path counts as one), is refused with `stale: true`, and **replaces itself**
  (`anycu-mcp/src/handover.rs`), so no agent has to be restarted after an update:
  - It `execv`s the file now at its own path: same process, same stdin and stdout, same arguments. Only a regular file at
    `<name>.app/Contents/MacOS/anycu-mcp`. The new program is a new connection, judged by the app like any other.
  - Carried over a private socket pair the new program inherits (`--handover <descriptor>`), never a file or the environment:
    the agent's `initialize` params, the session token, the operation number, the requests not answered yet (the call in
    flight first, with its operation's identity, so it never runs twice) and the start of a half-read message. The bridge
    reads stdin only while it holds its inbox, so nothing is lost in between. The new version reads what an older one wrote:
    never rename a carried field.
  - Once, until the app accepts it: an app that always refuses can't make a loop. The result of the first call after it ends
    with one sentence saying that AnyCU was updated.
  - If it can't (no such file, more than about 4 MB to carry, `execv` fails, refused again), every call answers `STALE_BRIDGE`
    ("Nothing was done. AnyCU was updated while this agent was running. Ask the user to restart this agent…"). Only a call the
    old app had already received when it quit is reported as "outcome unknown". A bridge from before this existed says that
    for every first call after an update.
  - The Chrome extension's host needs none of it: it ends when the app quits, and the extension starts a new one within 30 s.

## Updates
- **AnyCU updates itself by running its own installer**, `install.sh`: one way in, one certificate to trust, no other code in
  the process and no entitlement (not Sparkle: loading its framework needed
  `disable-library-validation`, with which any program could run its code as AnyCU). `Updates.swift` checks, asks and tells;
  `ffi/src/update.rs` runs the script; `LaunchRules.swift` holds the decisions.
- **Who looks**: a build people use (`Updates.available`). A dev build and the probe have no menu item, no settings rows and
  make no request; a dev build with `ANYCU_RELEASE_BASE` (the `update` suite) does. A release build doesn't read that variable.
- **The check**: once a day while `general.check_for_updates` is on (default; changing it loosens nothing), and when the user
  chooses "Check for Updates…" or Check Now. It is one request for the file `VERSION` of the newest release. It carries the
  address, the program name "AnyCU" and `Accept` headers that are the same for everybody: no version, no language, no
  identifier. Versions are compared part by part as numbers; an answer that is no version counts as none.
- **What shows**: a newer version is "Update to 1.0.1…" at the top of the menu (instead of "Check for Updates…"), a small dot on
  the menu bar icon and the same button in Settings → General. No window opens by itself. The daily check never says that it
  failed; the user's own check always gets an answer.
- **Nothing is downloaded or installed by itself**: only after "Update and Relaunch". There is no switch to change that.
- **The script** is compiled into the executable (`include_str!`), never read from the bundle: a changed file in a copy of the app
  must not run as AnyCU. Only `/bin/sh` is started, with the script on standard input and a clean environment (`PATH`, `HOME`
  and the `ANYCU_` variables it needs). It checks the checksum, then the signature against the pinned certificate, then that the
  download is exactly the version asked for and newer than the installed one: an old release can't be put back this way. Only
  then does it ask this one process to quit.
- **An update never interrupts an agent**: while a task is open (waiting and paused ones too) or anything is paused (Pause
  All too, with no agent connected: a new AnyCU starts without the pause), it waits, and the menu says "AnyCU updates when your
  agents are done" or "AnyCU updates after you resume" (`LaunchRules.mayRelaunch`). If an agent begins during the download, AnyCU
  declines the installer's request to quit (`putsOffQuit`) and starts again when the agent is done. A quit by the user or at log
  out always goes through, and then nothing is installed. As after any quit, a new AnyCU doesn't know what was stopped before.
- **No file goes right after its program's start**: the script waits until the app and every agent's bridge from that copy
  started at least 30 s ago (`SETTLE` in `install.sh`), before it asks AnyCU to quit and once more before the swap. macOS checks
  a program shortly after its start, and one whose file is gone by then can end in a logout. An app open for longer waits
  nothing. After five minutes of new starts it gives up. Every program of AnyCU notes its start as the time of one file
  (`anycu_protocol::note_start`), so one that has ended by then, such as the bridge's `turn-ended`, counts too. Only the
  wait after the quit gives up: AnyCU itself starts a helper every second while its permission panel is open, so the wait
  before the quit goes on after 30 s. An agent's call opens AnyCU when it is closed, so the old copy may run again by the
  time of the swap: it is asked to quit after it and ended if it doesn't (then it gets up to 5 s to be gone: macOS may open nothing while it
  still counts the dying copy), the new version opens, and the old files are deleted no sooner than 30 s
  after their program's start. A copy that moves to Applications over another one does the same (`AppPlace.swift`; its own
  start doesn't count there), and Uninstall waits too (`LaunchRules.unsettled`).
- **The new copy must not have the old one's dates.** macOS starts an app under the code hash LaunchServices has on record
  for its place (`trustedCodeSignatures` in `lsregister -dump`; "Launching … with constraint" in the log). Measured on
  macOS 27.3.1: with the bundle's and the program's modification dates both the same as recorded, to the second,
  LaunchServices kept its record of the old copy, although the record holds the inodes and those had changed. The new copy
  was then started under the old hash and refused ("Launch Constraint Violation"): nothing opened, and `open` reported
  no error. With another date on the program the bundle was read again, and the new copy opened. Two releases never share
  those dates, each being signed when it is built. The `update` suite did: both of its copies come from one build, and
  signed within the same second the new one never opened (2026-12-26, three checks of the release gate). The suite now
  signs the new copy at least a second later. The installer doesn't change the dates itself (a `touch` of the bundle
  after the swap was not tried, nor whether the bundle's date alone would do).
- **A failure is told once**, with its reason and the install command to copy. Before the quit, the running app tells it. After
  the quit, the script puts the old copy back, writes the reason to `update-failed` in the state folder and opens the old copy,
  which shows and deletes it. A block by macOS's App Management would show there.
- The path stays the same, so the agents' entries and the Chrome messaging host do too; launch repairs them as always.
  Agents that are running go on: their bridges replace themselves (see Permissions pending and bridge version).

## Onboarding
- **AnyCU runs from an Applications folder** (`AppPlace.swift`), because agents' settings and Chrome point at files inside the
  app. A release build anywhere else (Downloads, the disk image, macOS's random read-only place for an app nobody moved)
  asks "Move AnyCU to your Applications folder" before anything else happens, and quits if the answer is no. It copies itself
  to `/Applications`, or `~/Applications` when that can't be written, without the quarantine mark, opens the copy and
  quits; the original stays where it is. A copy already there is replaced only after a question that names both
  versions, and another app of that name never. Dev builds and the probe don't ask.
- The window "Welcome to AnyCU" (880 × 560): what to do on the left, a stage on the right. `OnboardingModel` holds all it
  shows and mirrors the core while the window is open; the views never read `Core.shared` themselves.
- Five steps: Welcome, Permissions, Agents, First task, Done. Each change is kept in `UserDefaults` (`onboarding.step`), so
  a closed window, or a relaunch for Screen Recording, comes back to the same step. Only the last step's Done sets
  `onboarded`. A test instance (dev hooks) shares the installed app's defaults and writes neither.
- The footer's primary button is always the next thing to do, and Return presses it. The only ones ever
  disabled are Connect in Agents while no agent is ticked and Continue in First task while it waits. While agents are being connected "Connecting…" stands in its place.
  - **Permissions**: one row is open, the first that still needs something, and the primary button is "Open System
    Settings" for it until both are there ("chosen apps" counts), then Continue. Before the click the row says what macOS
    will warn about; after it only "Follow the steps beside System Settings.": the steps are in the helper's panel and
    nowhere else. If the user closes the panel, the row is as before the click. "Quit and Reopen AnyCU" shows once
    Screen Recording was asked for 30 s ago. A card too tall for its place scrolls; the footer stays.
  - **Chrome extension row**: only with Chrome installed; it never holds up Continue. "Set up…" starts the guide
    (Chrome extension, below), and the row says "Follow the steps beside Chrome." meanwhile.
  - **Agents**: the installed agents, none ticked: the user picks. While none is ticked the button is a disabled Connect,
    with Skip beside it; once one is connected or has failed, or when none was found, it is Continue. Only Connect writes to an agent's settings. One
    that fails shows why, is unticked and doesn't hold up Continue; ticking it again tries again.
  - **First task**: Continue needs a task that works when the step appears or starts after it. "Skip for now" always goes on.
    Once the task is over the stage says "That was <Agent> in <App>." over the window's last picture.
- Other ways in: a permission that went missing after the setup opens the permissions card alone ("AnyCU needs a permission
  again", menu bar "Set Up Permissions…"; no Chrome row). While the setup isn't finished the menu bar says "Finish Setup…".
  The probe build has Welcome, Permissions and Done only.
- **The stage** plays scenes made of the app's own pieces (`AgentCursor`, `ApprovalCard`, `AgentChip`), each a pure function
  of its second (`SceneView`), 9 s long (the sign-in 10 s). The pointer over it pauses it, and nothing plays while the window can't be seen.
  With Reduce Motion a scene stands at its poster moment and only the dots change it, with a cross-fade. VoiceOver reads the left side, then the scene as one picture (its caption), then the dots.
- Eight scenes (`SceneKind`; `OnboardingScenes.swift`, `OnboardingScenesMore.swift`), played by step
  (`OnboardingModel.playlist`). A scene shows only what the app does, in the app's own words: change one with the feature.
  - Welcome: works in the background, any agent any app, you stay in charge.
  - Permissions: Control of apps → background, Screen Recording → see everything, each with a line of its own; the Chrome
    row, and all done with Chrome installed → your tabs stay yours; all done without Chrome → you stay in charge.
  - Agents: any agent any app. First task: background, then the live window. Done: menu bar, sign-ins, off-limits.
  - "Any agent, any app" shows up to three of the user's agents (ticked first, then connected, then the rest; one for each colour), or
    Claude, Codex and OpenCode when none is installed. A tick changes it at the scene's next start.
  - "Your tabs stay yours" names the Chrome extension, because without it an agent gets a browser window of its own. "In your menu bar" presses the user's own Pause shortcut; without one the agent stays paused.
- In First task the stage shows the agent's real window from its first action on (`LiveWindow(onStage:)`): the same capture
  as the floating preview, in a second layer. It is captured also while the floating preview is hidden or minimized, but
  not when the preview is set to never show.
- The guides' floating panels (`SidePanel.swift`) stay beside the other app's window, take no focus, and hide while the user
  is in an unrelated app. When the thing is done the window the user came from is back in front, unless they closed it.
- Dev: every state is a sample in `OnboardingSamples.swift`. `--render-ui <folder>` draws them offscreen and writes what
  VoiceOver reads of each to a text file (`RenderUI.swift`). Dev hooks: `welcome-step` shows a live step, or with `state` a
  sample in the real window (`appearance` light | dark); `show-panel` / `hide-panel` show one panel, opening nothing else.

## Hand-offs
- A step in the agent's window that the user does themselves while the agent's call waits
  (`runtime/src/tools/handoff.rs`, `Runtime::ask_card`). It is an approval card (`AskKind::HandOff`) with a second stage.
  It asks in every mode and tier, while `approvals.hand_off_sign_ins` is on (default; off: no card, typing into a
  password field is refused as before).
- What counts as a sign-in step (`Policy::check`, `Check.sign_in`):
  - text or a character key for a password field (nothing to continue: AnyCU never types there);
  - submitting a form while a password field is visible. In an extension tab the page's structure decides
    (`web::SIGN_IN`, run in an isolated world; `web::submits`): the submit button of the password's form, Return in that
    form, any button when there is no form element, and script buttons with a sign-in word. On the Accessibility route
    (`policy::may_submit_sign_in`; in a browser only on the page, not in its toolbar) a control whose name holds sign in,
    log in, login, sign on, continue, next, submit, unlock or verify, or Return in a one-line text field. **English only**;
  - a control named "sign in with", "log in with", "login with", "sign up with", or "continue with" Google, Apple,
    GitHub, Microsoft or Facebook, on any page (English only).
  A plain "Sign in" link is none. Whatever asks as risky in the app's tier and mode (paying, "Delete account", "Send",
  Return in a messaging app) asks as risky, not as a sign-in; once allowed, the action goes out without a second card.
- Return in a field can press a button that pays without touching it ("Paying asks in every mode",
  `approvals.ask_for_payments`; `policy::Check::pays`), and that question comes before the sign-in card. A card that pays
  names the website when its address is known (`policy::Check::site`, from `Hand::site`), never the page's title; a page that is on another site after the answer gets nothing. In an extension
  tab the page's structure decides: the default button (the first submit button, wherever it stands) of the form the
  field is in, by its label, text, `alt` or `title` (`presses` in `web::SIGN_IN`, read in a world of our own;
  "Press Return, which presses “Place order”"); a form that can't be read takes no Return, and
  a focus the page's tree doesn't list is looked up in the page (`web::active`). A field in no form, or in one
  with no submit button, asks nothing. On the Accessibility route a form shows only when
  the page names it: Return in a one-line text field of a web page asks when the page has a button that pays, scrolled
  out of view or not, that can belong to the field's form (`Engine::form_buttons`, `tools::paying`; "Press Return on a
  page with “Place order”"): in the same named form or search area, or with neither in one, and not in a header or
  navigation the field is outside of. A named form without a button of its own is sent from outside, if at all, so its field
  is judged as one in no form. A button that opens a menu counts by its own name, never by the option it shows; a menu item
  counts; a link with an address never does. "Subscribe" and "Donate" (`policy::is_sign_up`) don't count in a footer that
  has a text field of its own, unless they name an amount: that is a newsletter's form (`windows::own_corner`; a side bar
  counts, for a checkout has its button and its promo code there). Names are judged whole. A page that
  can't be read (the field, a place above it, or no end of it within 2.5 s) asks as that. It asks nothing when the field is a search
  field by its role, subrole or name, never by what it holds (`policy::may_submit_form`). `type_text` with a line break
  counts as Return on both routes, although Chrome drops the line break in a one-line field when an extension tab
  types it (measured 2026-12-24). A yes to another question about the same action (sensitive text, files, the user's
  clipboard) is none to paying: that card follows as its own (`Policy::payment`, `tools::authorize_to`). What Return
  would pay with is read again after the last answer; a button nobody was asked about refuses, or starts the check over
  on the Accessibility route (`tools::pays_anew`). **Still asks without need**: a button such as
  "Subscribe" or "Donate" in a page's body or side bar, or in a footer without a field, beside a form without a name; a
  button with a long name that holds "buy" or "pay" as ordinary words. **Left out**: a paying button
  past the first 6,000 elements of a page (else every large page would ask), one that is no button by its markup, and one
  that belongs to a form from outside it (`form=`) when that form has a name and another button, or the button is in the header.
- `type_text` sends Tabs and line breaks as keys. In a page a line break after a Tab is refused before anything is typed
  (`return_after_tab`), and after any Tab or Return a further Return goes out only while the focus is where the text
  began, a space only while it is in a text field: they would press a button nobody was asked about.
- Both ends of a drag to a pixel are compared with what was judged right before it (`Approved::target`, `end`); an end
  that can't be told refuses the drag.
- After every answer an extension tab is judged again without asking (`web::still_ready`: the tab's address; `press_key`:
  the focused element is the one that was judged; text: the field is still no password field and keeps the focus it is
  given, `web::has_focus`). A collected scroll does it before and after each step, and a refusal returns no lines.
- On the Accessibility route a password field counts when it is in view and near what the action touches (the element
  clicked, or the one the keys go to): anywhere in the window on most pages, among the nearest 3,000 elements on a very
  large one (`Engine::password_near`). Accessibility names no forms, but a form's parts are close together in the tree,
  so the search goes outward from that element, nearest siblings first (`Snapshot::password_near`; about 30 µs an
  element in Chrome: 87 ms for 3,000, 2026-12-24). In long native lists only the visible rows are searched. **Left out**: a sign-in whose button is
  more than 3,000 elements from its password field goes ahead without a card.
- Whether a password field shows can be unknown (an app that answers too slowly or not at all, a field whose place can't
  be read, a frame that didn't answer). An action that could submit a sign-in then counts as one. Finding none among the
  3,000 is not unknown.
- Keys that press a control are Return, Enter and Space with any modifiers, on both routes (`policy::presses`).
  A drag that starts and ends on the same button, link, menu item or pop-up button is a click, and is refused before
  anything is asked or sent (`Engine::drag_is_click`, `Snap::pressed`).
- A drag whose two ends lie in one other named control (a group, image or tab; `policy::is_control`, the same definition
  as for clicks) is judged by that control's name as a click would be: paying, risky labels and the sign-in hand-off
  (`Engine::drag_inside`, `Snap::shared`, `tools::inside_control`), and then by its two ends as before. The control is the
  nearest element that holds both ends; one without a name goes by the text of the end inside it, and one with no name at
  all adds no question. Sharing only a list, a row, the page or the window is not one control, and a drag inside a slider,
  a scroll bar, a text field or (extension) a canvas is its own thing. Selecting the text of a heading "Sign in" by a drag
  beside a password field is therefore handed over, as a click there is. In an extension tab a click or drag on a plain
  element (no button, link or field, at most 60 characters) with a sign-in word in the password's form counts as well.
- A field seen as a password field stays one when a "show password" button turns it into plain text: its value is in no
  rows or results, typing there is the user's step, and it still counts as a visible password field. Accessibility
  route (`ax/src/tree.rs`, `keep_secure`): known by the element, else by its name in that window, else (no name) by its
  place; for all sessions, until AnyCU quits (the last 256 fields). Extension route (`Web::passwords`): by Chrome's node
  id and document, per session and tab, and when the page re-creates it, by its name, id or label in the same document
  (`web::PASSWORDS`). There a field also counts from the start when its `autocomplete` says `current-password`,
  whatever its type, or `new-password` and its name, id, label or placeholder holds a word for password
  (`password_words!`, 17 of them in 14 languages; `password_fields!` is the one definition). Many sites put `new-password`
  on ordinary fields to stop autofill: those are text fields. **Left out**: a `new-password` field that shows its text
  from the start and is called nothing like a password is read as a text field, until AnyCU has seen it as a password
  field once.
- Before anything is typed, set, pasted, selected or copied through Accessibility, the field is asked whether it is a
  password field (`ax::is_secure`: yes, no, can't tell). "Can't tell" refuses: nothing was typed, look again.
- Pictures for agents (window, menus and pop-overs, extension tab, Appshots, the copies kept in Activity) have every known
  password field and every frame of a blocked website covered in grey, 2 points larger on each side (`capture::Picture::encode`). The places are read before
  and after the picture is taken (`engine::steady`); when one can't be read or they moved twice, no picture is sent and
  the result says so. The rows still are. The user's own preview shows what the page shows.
- Through Accessibility a browser goes on answering for the fields of a page it has left (it keeps it for Back) or that is
  in another tab. Such a field is left out, never forgotten, only while its page says it has no window **and** another
  loaded page shows in its place (`ax::settle_left`): Chrome leaves the old page's picture up for up to 4 s, until the
  next one draws, and lists no loaded page meanwhile. Any other answer, or none, and the field is covered.
- A page the browser doesn't keep is destroyed: its elements, the page's too, answer that they are invalid at once, while
  its picture stays up as long as a kept one's (Chrome 159, 2026-12-24, going to a page busy for 3 s: invalid from the first
  read, 0.4 s after Return, the old picture until 3.0 s, the next page's at 3.2 s). Chrome destroys a page sent with an error
  status or reached by a POST; it keeps one with `no-store` or an `unload` handler, but may destroy a kept one at any time. A field that is gone is therefore left out only when the page it was in is still shown (the
  page removed it) or another loaded page shows in its place, as above; until then no picture is sent, because the field's
  last place may have scrolled since. Once the next page was drawn a destroyed page counts as gone for good. A sign-in page
  in an app that then shows no web page in its place keeps the pictures of that window back. When it can't be told
  whether a field is in a page (an answer missing on the way up to its window), it is not taken for a native one
  (`Secure::told`): it is asked again at every read, and once gone it holds pictures back until a loaded page shows where
  it was. **Not covered**: a password field in a *frame* that goes to another page while the page around it stays counts
  as removed by the page; whether Chrome keeps the frame's old picture up meanwhile is not measured.
- **Limits**: a field that was never seen as a password field, with nothing in its markup that says password, can't be
  known. Nor can, through Accessibility, one the app re-created beyond the part of a large window that was read. In an
  extension tab a frame of another site inside a frame of another site isn't searched.
- Hidden password fields don't count: collapsed, transparent, `aria-hidden` or off the page. In an extension tab a field
  further down the page counts; through Accessibility it must be inside the window.
- The card (blue; Preview, "The look of a card"): Show page (`show_approval`: the same as a click on the preview's picture), Let it continue (this one action
  goes ahead; the next step asks again), Not now. The text says what "Let it continue" does (`clicks "Sign in"`,
  `presses Return in "Password"`). In a browser the place is the website; when no address can be read, the app, with the
  window's title only as `window "…"`. Names and titles are the page's words: one line, at most 60 characters, in
  quotation marks. After Show page: Done and Not now, and the text no longer speaks of "Let it continue" (`after_show`). The whole wait lasts
  `approvals.timeout_seconds`. It ends by itself when a password field that was seen is gone in two looks in a row (one a
  second, before Show page too), its window or tab closed, or the tab went to another website. With no password field seen
  only Done ends it. On the Accessibility route a look asks only the field that was found; it searches again only when
  that is gone (`Engine::password_still`). With none found at the start it doesn't search again, so a field that comes up
  later is not noticed there and the user presses Done. Never while the Mac is locked.
- On Done the app the user was in before Show page comes back to the front, and reading the window parks the agent's own
  browser window again. In Chrome the tab the user was on is not shown again.
- The result names what is known and that the agent's action was not sent, with the window's rows as they are now (a full
  read: it clears "the user changed this window"). Status `handed_over`; a batch stops there.
- A read, `open_window` or an action's result for a page with a visible password field ends with one line saying whose
  step the sign-in is.
- `wait_for(user="…")`: the agent's words (one line, at most 140 characters, hidden and control characters removed) in
  quotation marks on the same card, for anything only the user can do. It works with the switch off too.
- A call the agent gave up on does nothing more. Agents have their own limit for a tool call (Codex 60 s unless its entry
  says otherwise, see Connecting agents; Claude Code 30 minutes for a silent call, after 2 minutes it goes on in the
  background), and the user can interrupt one.
  - The bridge reads the agent's messages while a call is in flight. `notifications/cancelled` for that call, or the
    agent closing its end, sends `Cancel` with the call's `op_id` on the same connection; a call still queued in the bridge
    is dropped. The agent gets no reply to a cancelled call. The runtime takes a `Cancel` only from the session that made
    the call (`server.rs`).
  - Some agents kill the bridge as they quit, before it can say so (Claude Code sends SIGINT first). So a call whose
    connection closed and that no connection asks about again within 3 s is cancelled too (`Runtime::caller_left`). An
    answer given in those 3 s still counts.
  - Any card the call waits on (approval, website, hand-off) closes as a decline, and Activity says "The agent stopped
    waiting. Nothing was done." Without a card the call stops at `Runtime::gate`, where Pause and Stop are checked; waits
    end there too. Input already sent is not undone.
  - The stopped result is kept for that operation like any other. A cancelled call is never sent again by the bridge.
- While a call is in flight the bridge sends `notifications/progress` every 15 s when the agent gave a progress token.
  While a card waits it says so (`message`; Answers in chat).

## Answers in chat
- AnyCU asks a card's question in the agent's chat too, with MCP elicitation. The first answer counts, from the chat or from
  the card. On by default for every agent with a rule (Settings → Agents, `answers_in_chat`; a rule stored without the field
  counts as on, except in a file from before settings version 10 with `approvals.require_auth_to_loosen` on: those rules start
  off, and so does every rule made while that switch is on). Turning it on again is a loosening, and so is forgetting an agent it is off for. A program it is off for doesn't get
  it back under a new name (`set_rule`). A program without a rule (one that can't be identified) is asked about on the Mac only.
- **An answer from the chat is the agent program's word, no proof of a person.** A hook can give it, and so can a model with
  a shell that starts the bridge itself. Hence the rules below.
- **Which questions the chat may answer** is decided by `Policy::chat_may_answer`. It runs the same check as if the mode were
  Autonomous. When that asks nothing about the action, the chat may answer. When that asks as risky (paying, sensitive
  text, terminals, the user's clipboard, files for a website), it may only where `Policy::chat_answers_all` says so: the mode
  is Autonomous, or the user opted the agent in (`answers_all_in_chat` in its rule, off; on is a loosening; it does nothing
  while `answers_in_chat` is off). Files on this Mac opened in a browser follow `chat_answers_all` too. A new website may
  always go there. An app set to "Ask first" stays on the Mac.
- **A sign-in is never answered in the chat.** The whole action is judged, not the one question, because a yes to one can
  stand for another (a "Delete account" button that also submits a sign-in). So nothing about an action goes there when it submits
  a sign-in form or may (`Check.sign_in` is yes, which is also what "can't tell whether a password field shows" gives for an
  action that could submit one; Hand-offs says what counts), when its target is a password field, or when its control is named "Sign in with …". A click that gives files
  to a website is judged for that too. `Runtime::ask_card` also refuses by name the kinds that are the Mac's: a hand-off
  (`wait_for(user=…)` included), a new program and an app's first use.
- While `approvals.ask_for_payments`, `ask_for_terminals` or `hand_off_sign_ins` is off, nothing goes to the chat: AnyCU then
  doesn't find out whether an action pays, goes into a terminal or signs in, so it can't tell. Only a new website still may.
  Sensitive text counts as asked in every mode here, whatever its own switch says.
- What an agent sent to one target over several calls stays on record (`tools::remember`) until the user says yes on the Mac
  to the question about it, or the policy refuses. A yes to another question, or one from the chat, clears nothing. A call
  that was declined, or given up on, leaves the record as it was before, because nothing of it was sent.
- `accept` is Allow once, never "Always allow" (for a website: for this session, as on the card). `decline` is Don't allow.
  `cancel`, an error, no answer, or an answer after the card was answered or closed changes nothing: the card goes on.
- An answer counts only from AnyCU's own bridge, checked by its signature, on the connection whose call waits on that card,
  and only while the switch is on (`server.rs`, `Runtime::answer_in_chat`). A card asked while the chat could answer every
  question takes no answer from there once it can't. A bridge that reconnects takes its question
  back; the card on the Mac goes on. A build signed ad hoc can't recognise its bridge, so nothing goes to the chat there.
- After a yes everything is checked again right before the input, as after a click on the card.
- The message is the card's title and reason, with secrets hidden as in everything an agent reads, and "AnyCU also shows this on
  your Mac. The first answer counts." Activity says "approved once, in the agent's chat" or "declined, in the agent's chat".
- On the wire: the bridge says in its `Hello` whether the agent's `initialize` declared elicitation with forms (`elicits`).
  The runtime sends `Ask` when a card opens and `AskDone` when it closes, to every bridge that says anything about it; an
  `Ask` with no message is a card that is asked on the Mac only. The bridge sends `elicitation/create` with an id of its own
  (`anycu-ask-<call>-<card>`), passes the response on as `Answered`, and takes an open question back with
  `notifications/cancelled`.
- Progress of a call that waits on a card has a `message`: "Waiting for your answer on the Mac." or "Waiting for your answer
  in this chat or on the Mac."
- The switch can't be turned on while the agent is connected and its app says it can't show questions. With no connection
  open it can: AnyCU keeps no record of what an app could do last time.

## Terminals inside apps
- Terminal apps are hidden. A terminal inside another app or a web page asks before text or keys go into it, in every mode
  and tier, while `approvals.ask_for_terminals` is on (default; off is a loosening). `Policy::terminal_decision`.
- The engine reports only facts (`engine/src/terminal.rs`, `Engine::terminal`), read when text or keys are about to go out:
  - `known`: the element, or one around it up to its page or window, has the class `xterm`, `xterm-helper-textarea` or
    `xterm-screen` (`AXDOMClassList`): xterm.js, which VS Code, Cursor, Windsurf and most web terminals use. `None`, can't be
    told: nothing has the focus, the app didn't answer, an open menu has it, or what has it is only a window, a page or a
    native group, as in an app that draws its own content (Zed).
  - `name`: for a native text field or area, its title or description, else the nearest one around it below the window.
- The policy judges them (`policy::terminal`): xterm.js counts in every app. In the apps of `SHELL_CAPABLE` a name that holds
  "terminal" or "console" as a whole word counts too, and "can't tell" asks, with a card that says so. Elsewhere "can't
  tell" is no. In a page only the classes count: a file open in an editor may be called "terminal.rs". The list holds the
  start of each bundle id, so Insiders, preview and nightly builds count, as with browsers.
- In an extension tab the page is asked for the class names around the element, or around what has its focus, in a world of
  our own (`web::terminal_at`). A page that can't be read takes no text or key.
- What asks: `type_text`, `paste`, `set_value`, `press_key` with any key or shortcut, AXConfirm, and a menu's Paste (judged by
  what has the keyboard focus). Reading, clicks, scrolls and drags don't. In a `batch` each such step has its own card.
- A yes covers one call, in every app alike. An app that names only its window (Zed) can't tell its editor from its
  terminal, so there every key and every text asks; one `type_text` with the whole text is one question.
- The card: "Let Codex type into the terminal in Cursor?", then the text or key and "A terminal runs what is typed as a
  command." Secrets are hidden as in what agents read, a line break shows as ⏎, a character nobody can see as �, and of
  more than 600 characters the start and the end show, with how many are left out. What was hidden as a secret could be part
  of a command, so the card says how many characters and line breaks that is.
- It takes the place of "Return in a text box on a web page" and of the question for each step. Every other card (paying,
  sensitive text, your clipboard, the sign-in hand-off) comes first and the terminal's after it: neither stands for the other.
  A pop-up's Paste option is asked about, and checked, apart from the action's own target (`Approved::paste_terminal`).
- Right before the input the target is judged again by the same rule (`Approved::terminal`; `same_terminal` in an extension
  tab): what wasn't allowed to go into a terminal doesn't, and a yes counts for the terminal it was given for only. That one
  is known by its element (the outermost of an xterm.js terminal), in an extension tab by frame, document and node: another
  field, window, page or frame, or the page loaded again, asks again. After a named element was focused, what really has the
  focus is judged.
- In text with a Tab or a line break the focus is judged before every part after one, and the rest isn't typed if it moved
  into or out of a terminal. Apps report a new focus late, so it is read until it moved, or the field shows the tab or line
  break, for at most 250 ms (`settled_focus`). A report later than that lets the next piece of text through; the check before
  the Return after it still stops it from being run.
- A terminal shows no value to read back: xterm.js empties its field after each key. So "the first keys arrived"
  (`keys_arrived`) isn't asked of one, and the result says the text was sent and can't be confirmed. `paste` goes straight
  to the clipboard there, never through `AXSelectedText`, which could put the text in twice.
- **Left out**: a native terminal whose text field has no such name, or in an app that isn't in `SHELL_CAPABLE`; a web
  terminal not built with xterm.js; a button, menu command or task that runs a command; text dragged into a terminal.

## Tasks
- Tasks (`runtime/src/tasks.rs`): a task folds the connections of one agent *process* (the socket records the pid
  behind the bridge) and ends on the agent's turn-end signal, after `agents.idle_end_seconds` without a call (10 s;
  120 s with a hook), when the agent quits, or on Stop; never while a call is in flight. At the end: leases released,
  the clipboard put back, blank windows and the browser windows the agent opened closed (the ones that stay named; Browsers). The preview and the menu bar show
  tasks, not connections. The socket accepts `TurnEnded {}` only from the signed bridge, for the process behind it
  (`anycu-mcp turn-ended [--then prog…]`: never starts the app, never prints).

## Preview
- The preview (`app/.../Preview.swift`): one agent = its live window shaped like the app's window; the minimized style is remembered (a tab on
  the screen's right edge, `EdgeTab`, or nothing with `preview.minimized_hidden`); the controls show only while the
  pointer is on the preview; a click on the picture brings that window to the front for the user (core command `show_task` → `Engine::show_window`: unpark, un-minimize, AXRaise, activate; a background tab: the extension's `show` makes it the active tab and Chrome comes forward), where the preview then hides; × hides for the current task only; capture stops when a task is done. Dev hooks
  (`ANYCU_DEV_HOOKS=1`, dev builds): `us_start_dev`, `preview-state.json`, `io.github.anycu.dev.preview`
  notifications; `tests/e2e/test_session.py`. The state file is written only when what it says changed; `open-welcome`
  writes the list of setup samples once to `welcome-states.json`. The stream asks for Display P3 by name
  (`WindowStream`): with the display's own profile Core Animation reads 4 KB of it again for every frame. A frame
  with the same pixels as the last one is not shown again; the first of a new capture always is.
  With two or more tasks the cards are stacked (`LaunchRules.deckOrder`): those waiting for an approval in front, so the
  picture is the window the question is about, then the one the user clicked, the working ones, and those that ended. A click on a working card counts until its
  task ends. So when an agent acts again while its last task still shows its check mark, the working card is in front at once; the
  ended one, with its "Close its tabs" button, is behind it until its time is up, and a click brings it forward. A second approval
  has a full card of its own under the deck. While an approval waits a click on another card changes nothing, and once the front
  card's approval is answered that card stays in front (as if clicked): nothing slides under the pointer.
  A window narrower than its card is drawn in the middle of it. Every count goes through `LaunchRules.counted` ("1 agent working").
  Every view of a stream (a card, the onboarding's stage) has a layer of its own that starts with the last frame: two
  cards can show the same window (a task that just ended and the next one). A capture that fails or that macOS ends is
  tried again after a pause while its card shows (`LaunchRules.capturePause`: five times in about 15 s, then at the next
  change of a task), but not after "Stop Sharing" or a refused permission.
  In an open deck two cards lie in one row, equally high; three or four lie in two rows and fill the panel, a third alone in the middle
  (`LaunchRules.deckCell`). A card changes its place only by the order above, and none its
  size, when an approval comes or goes or a task pauses or ends. Each card has its picture,
  its agent's chip and Pause (Resume) and Stop, and Take over where the card is wide enough, each naming its agent; an ended task's card
  has the chip and, in the picture's place, its sign and "Close its tabs". The controls take no press in the first moments after the card came to its place or moved
  or the panel moved (`LaunchRules.mayAnswer`, as an approval card below), so a click meant for one agent never pauses or stops another.
  A paused agent's dot is orange on every card (`TaskInfo.chipState`). In a stacked deck the cards behind the front one show
  their glass and no content until the deck opens or they come to the front; VoiceOver reads each as one button, "<agent> in <app>".
  A card's form follows its width, never the length of a name, so all cards of an open deck have the same controls and one size of type; on a
  narrow one the chip has a row of its own. A name too long is cut, and its help text is whole.
  Hidden while the user is in the agent's window (`preview.hide_when_watching`, on: the app's front normal window is
  the task's, mostly on screen, so a parked sliver doesn't count; the thin windows macOS gives
  an app, 64 pt or less one way, are passed over (`LaunchRules.frontWindow`); a Chrome extension tab: Chrome in front and the
  tab active in its last-focused window, `showing` of `tab_picture`, asked of the extension once a second) and while an
  app is full screen (`preview.hide_in_full_screen`, on: a window covering a display is asked for AXFullScreen,
  `WindowGroups.fullScreenWindow`). **The approval card of an open deck offers no yes**: with two or more agents the deck opens when
  the pointer comes to it, but not while an approval waits: the asking card stays in front, full, and is answered with one click. A deck that
  was already open when an approval arrives stays open, so no Allow appears under a pointer about to click something else: the asking
  agent's card comes to the front place in the approval's tint, and the approval lies under the cards with its whole text, Don't allow (Not now)
  and Review. While an approval waits, the deck closes only once the pointer is off the place the closed deck takes
  (`PreviewController.pointerLeft`): it can be higher, and its yes must not come up under a click meant for the app below. Review closes the deck and shows the card with its yes. After the last answer the
  deck opens again only when the pointer has left and come back. Only the stacked deck's card has Allow, Always allow, Let it continue and Show page.
  A hand-off's Done stays on the card under an open deck after Show page: it allows nothing. With an approval the panel is as high as what it shows needs
  (`LaunchRules.deckHeight`; each approval's card is measured at its own width), and never lower than without one. A preview near the screen's bottom grows
  upwards and goes back down after it. **A card takes no answer in its first moments**
  (`LaunchRules.mayAnswer`: half a second, or the user's double-click time when longer, from when it is drawn, moves (also with the panel), or shows another question or
  other buttons), so a double click never answers two. An approval always shows. Re-checked on app activation and Space change; a 0.5 s
  timer runs only while the front app is a task's app.

- **The look of a card** (`ApprovalCard`): three tones, the hotter the less it can be undone. The
  core decides, where the ask is made: `AskKind::Risky { critical }` (`policy::Critical`, `money` or `delete`) is red, any
  other `Risky` orange, every other kind blue. It is only the look: what asks, and when, never depends on it. Critical are
  a payment, a card number or an IBAN about to be typed, and a delete past the Trash or of the Trash (by the file effect,
  or by a delete button that says so: "Empty Trash", "Delete Immediately", "permanently", "forever"; English only). A
  plain "Delete" is orange. Each tone has symbols of its own, and VoiceOver reads "Caution", "Critical, about money" or
  "Critical, deletes for good" first.
  Row 1 is always the no and the yes, equally wide; a third answer (Always allow, Let it continue, the Done
  of a step the agent asked for) lies under them over the full width, smaller. No key answers a card.

## Connecting agents
- Codex's `anycu` entry gets `tool_timeout_sec` on connect and at the launch repair (T3 Code's limited entry too): the
  longest wait for one action with the current settings (a 30-minute pause, two cards, another agent's window, a minute),
  at least 600 (`codex_limit`). A larger value stays, a value AnyCU can't read is left alone, and it goes with the entry. A
  setting changed later counts from the next launch. A batch in which several steps ask can take longer; it is then
  cancelled.
- An agent is connected when the user connected it: Connect in the onboarding or in Settings → Agents (or
  `open -a AnyCU --args --connect <id>`). The `anycu` entry in the agent's own config is the only record
  (`agents::status` reads it); AnyCU's settings hold none.
- A new program asks once (`runtime/src/newcomers.rs`). New: its agent name has no rule in `agents.rules`.
  - `agents.new_agents` (Settings → Agents, "A new program"): `ask` (default), `allow` (a rule, turned on, when it
    connects) or `refuse` (a rule, turned off). Towards `allow` is a loosening. The old `allow_new_agents` became `ask`
    (on) or `refuse` (off).
  - With `ask`, its first call, `list_apps` included, shows "Let <agent> use AnyCU?" with the program and its signer,
    and waits. Allow and Don't allow both make the rule, bound to the program. No answer in time, the agent giving up,
    Stop, or the app not open: refused, no rule, and the next call asks again. Several connections of one program share
    one card. A program that can't be identified (no signature or path to be had) never gets a rule: either answer
    counts for that connection, and the next one asks again (the card says so); `allow` and `refuse` decide about it
    without a rule. An empty identity in the settings matches nobody. The mode (Autonomous, Full access) changes nothing here.
  - Connecting an agent in AnyCU is the answer for it only when AnyCU knows its maker (`agents::known_signer`: Anthropic
    for Claude Code and Claude, OpenAI for Codex): it makes the rule, turned on and bound to that signer, under the name
    its sessions report (`agents::session_names`; for T3 Code, the agents it runs that have an entry). Another program
    under the name (also Claude Code run by a Node.js of another signer) is "<name> (other program)" and asks. For
    every other agent connecting makes no rule: a name is anyone's, so its first call shows the card with the program
    and signer (`refuse` refuses it, connected or not). An agent that already has a rule keeps it, also when it is turned off, and connecting turns
    nothing on for a signer that is turned off under another name.
  - A rule bound to nobody (settings from before this) lets in only the known maker; without one the first program asks,
    and Allow binds the rule to it with its limit kept. One that is turned off refuses whoever uses the name.
  - Rules in settings from before v8 (`Agents::bind_old_rules`): one that names no program (no identity, the bridge itself,
    a gone copy of Claude Code) is bound to the name's known maker, or removed when there is none and it limits nothing. A
    second name for the same program goes; "off" and the stricter tier win.
  - An update replaces the bridge's file while agents run it, and its signature then can't be checked. Such a bridge gets
    no session and no card (`server::stale_bridge`); it replaces itself (see Permissions pending and bridge version).
  - Connect says when the agent can't be used yet: new programs are refused and its maker isn't known, its rule is turned
    off, or it starts turned off because another agent of the same maker is.
  - Other approval cards name the program and its signer only when the agent's name alone doesn't say who it is: no
    signer Apple vouches for, a program that can't be identified, or an "(other program)" name (`newcomers::vouched`).
  - An agent whose rule is turned off is refused at every call, `list_apps` too. The same program under a new name
    starts turned off, without a question.
  - A name another program holds, by its rule or by an open connection, becomes "<name> (other program)", then
    "<name> (other program 2)" and so on: no program gets the answer given to another.
- An agent keeps its colour (`runtime/src/colors.rs`). One AnyCU knows has its brand's own accent, by whole words in its
  name, old names too ("Cursor" and "Grok Build"); a black-and-white brand without one that can be seen on paper is
  graphite. The values are in `colors.rs`. Any other agent gets the first
  colour of the palette that the fewest others have, when it first connects or is first listed as
  installed. It is kept in `agents.colors`, as an index; one kept from before an agent was known is ignored. The app
  reads the colour from the core (`Theme.agentColor`).
- The file of each agent: `docs/agents.md`. When an agent's file moved (Antigravity, VS Code, Windsurf), an entry in the
  old one still counts as connected, and the row offers Update. Connecting writes the new file and keeps AnyCU's entry in
  the old one right, because an older version may be the one in use; disconnecting takes both out.
- At launch the installed app (`Core.repairAgents` → `repair_agents`) registers the Chrome native messaging host and
  repairs what is connected (`agents::repair`): entries that run another copy of the bridge, turn-end flags that don't
  match their hook, Codex's approval for newly added tools and its limit for one call, turn-end hooks left without an
  entry. It never adds AnyCU
  to an agent or takes it out. An entry whose command isn't `anycu-mcp` is the user's own and is left alone.
- T3 Code runs other agents (Claude Code, Codex, OpenCode). Connecting it adds an entry limited with
  `--only-in t3-code` to each installed one that has no entry; the bridge then serves its tools only in T3 Code
  sessions. An agent the user connected itself already serves T3 Code and keeps its entry.
  - A limited entry never counts as that agent's own connection. The T3 Code row says which of its agents have AnyCU,
    and whether only inside T3 Code. It offers Update when one of them has no entry yet, and no button when all of
    them are connected themselves.
  - Disconnecting T3 Code removes only the limited entries.
  - Connecting an agent itself replaces its limited entry with a full one. Disconnecting it removes that entry, so
    T3 Code loses AnyCU with it too; the message says so, and connecting (updating) T3 Code brings it back there.

## Settings
- Panes (`SettingsView.swift`): General, Agents, Apps, Approvals, Browsers, Preview, Privacy, Advanced; each answers one
  question. A row is something a person decides. Every key, with its default, whether it can loosen a rule and its row:
  `docs/settings.md`; a unit test (`transfer.rs`) fails when a key or a default there is wrong.
- Unattended (Approvals) is turned on only after a question that says what it lets through ("Let agents work unattended?",
  Cancel as the default); the picker stays where it was until the answer. While it is on, the four switches of "Asked in
  every mode but Unattended" are disabled and their footer says that none of them counts.
- A row that doesn't count right now is disabled and its line says why first: the four switches of "Balanced also asks
  before" and the user's own words and apps ("Not asked in Autonomous.", "Every step is asked."), those words and apps
  while the switch they add to is off, the cursor in the Dock icon while AnyCU isn't in the Dock. Only "Longest wait" and
  "Space for screenshots" come and go with the row above them. The Approvals pane says what `Policy::check` does: change
  them together.
- The apps always hidden from agents are listed by kind, from `policy::BUILT_IN_BLOCKED` (command `blocked_kinds`).
- Export (`policy::transfer::export`): the settings as readable JSON with their version; the agents' rules and colours only
  when "Include the agents AnyCU knows" is ticked. Never the key or the signature.
- Import (`policy::transfer::import`, command `read_settings`): only says what the file would change. The sheet names each
  setting with its old and new value, what that loosens, and the keys this version doesn't know; then the app sends
  `set_settings`, so Touch ID applies as for a change by hand. The file is brought up to date on its own first, so an old
  file changes only the keys it holds; lists and rules are replaced whole. A newer version, a value that can't be read and
  a file that isn't AnyCU settings are refused. A new allowed website, a new agent and another program for a known agent
  are loosenings: the window can't add them, a file can; the sheet names the program each agent is tied to. Names count
  whatever their case, as in the policy (`settings::rule_for`); a file with two rules for one name is refused.
- At launch (`load_verified`, `runtime/src/lib.rs`) a correctly signed file is never saved over without being kept first, 0600
  in the state folder, unsigned and never read back: one of an older version, brought up to date, as `settings.v<version>.json`;
  one of a newer version, not read even in part (defaults), under the same kind of name; one that can't be read (defaults), as
  `settings.unreadable.json`. Each is said in Activity. If the file can't be kept, nothing is saved. Values come back through
  Import only, which asks before a loosening.
- Uninstall AnyCU… (`Uninstall.swift`, `runtime/src/uninstall.rs`; only a copy in an Applications folder, never a dev or trial
  build): stops every agent, disconnects each (entries limited to T3 Code and leftover turn-end hooks too), removes
  Chrome's native messaging host file and the login item, moves the app to the Trash and quits. A step that fails is named
  with what to do by hand, and the rest goes on. While an agent's settings still name AnyCU, the app and its settings
  stay, also when "Also delete my settings and activity" is ticked. That deletes the state folder and the app's
  preferences. The sheet names what only the user can remove (the two permissions, the Chrome extension) and the
  `.anycu-backup` copies that stay.
