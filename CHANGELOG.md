# Changelog

All notable changes to AnyCU are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.3.0] - 2026-12-31

**Agents that ask less**

Autonomous now stops only before paying and a few rare things, so an agent gives a file to a website without asking.
A new mode, Unattended, asks nothing at all, for work nobody is there to answer.

> [!IMPORTANT]
> If you use Autonomous: files now go to a website without a question. Private files and files AnyCU can't name still ask.

### Added

- **Unattended.** A fourth mode, for work nobody is there to answer: agents ask nothing, not before paying, typing into
  a terminal or giving a file to a website, and no sign-in is handed to you. Off unless you choose it in Settings →
  Approvals, which asks first. Blocked apps, blocked websites and password fields stay off-limits.
  ([#34](https://github.com/anycu/any-computer-use/pull/34))

### Changed

- **Autonomous.** Giving files to a website no longer asks in Autonomous. Hidden files, files in a Library folder, key
  and password stores, and files AnyCU can't name still ask. Balanced and Ask every step ask as before. ([#34](https://github.com/anycu/any-computer-use/pull/34))

## [0.2.0] - 2026-12-31

**Answer from your chat**

AnyCU's questions now reach you in your agent's own chat, so you can say yes or no from wherever you are. Writing a mail
no longer asks at every line, and agents keep working through an update.

### Added

- **Answers in chat.** AnyCU's questions also show in the agent's own chat, in apps that support MCP elicitation. The
  first answer counts, there or on the Mac. ([#21](https://github.com/anycu/any-computer-use/pull/21), [#28](https://github.com/anycu/any-computer-use/pull/28))
  - Paying and the other questions asked in every mode go to the chat only in Autonomous, or for an agent you allow it for.
  - Sign-ins and new programs always stay on the Mac.
  - On for every agent; Settings → Agents turns it off. With "Confirm with Touch ID to loosen a rule" on, it starts off.
- **A waiting call says so.** An agent's app that shows progress says when a call waits for your answer, and where you
  can give it. ([#21](https://github.com/anycu/any-computer-use/pull/21))

### Fixed

- **Mail.** Writing a mail in Outlook, Mail, Spark or Superhuman no longer asks before every Return or pasted line break.
  The Send button, the app's send shortcut and Return anywhere else in a mail app still ask. ([#26](https://github.com/anycu/any-computer-use/pull/26))
- **Codex.** Connecting Codex no longer breaks a config that writes `tool_timeout_sec` as a table. ([#25](https://github.com/anycu/any-computer-use/pull/25))
- **Updates.** Agents that are running during an update keep working, without a restart and without being asked about
  again. ([#30](https://github.com/anycu/any-computer-use/pull/30))

## [0.1.0] - 2026-12-28

**The first public release**

Computer use for any agent, on Macs with Apple silicon and macOS 26 or later. Claude Code, Codex and any MCP agent
work in the apps on your Mac, in the background, with a cursor of their own.

### Added

- An install command, `install.sh`, which checks the download's checksum and signature before it installs anything.
- Updates from inside the app: AnyCU looks for a new version once a day, and when you say so
  it runs its own installer, with the same checks, once no agent is working. Agents that are open go on with the new
  version. One that can't is told that nothing was done and to ask you for a restart.

#### Agents

- One MCP server for every agent, with 16 tools: `list_apps`, `get_app_state`, `click`, `set_value`,
  `type_text`, `press_key`, `scroll`, `drag`, `paste`, `select_text`, `perform_secondary_action`,
  `open_window`, `select`, `find`, `wait_for` and `batch`.
- Connect 17 agents from the app, among them Claude Code, Codex, T3 Code, the Claude desktop app, Grok Build, Gemini CLI,
  OpenCode, VS Code and Zed ([docs/agents.md](docs/agents.md) lists them all and says how far each was tried). Other MCP agents
  can use the configuration shown in Settings → Agents. Nothing is connected until you connect it.
- In Claude Code and Codex, connecting also lets the agent call AnyCU's tools without its own prompt: AnyCU
  does the asking.
- A program AnyCU has not seen before is asked about once, before it can do anything. Connecting Claude Code, Claude or
  Codex answers that for programs signed by its maker. Settings → Agents can refuse or allow all new programs instead,
  and shows the program and signer behind each agent.
- When an agent cancels a call, its card closes and nothing more is sent.
- Several agents at once, each in its own window and with a colour it keeps: cursor, preview and Chrome tab group.
- A token estimate for each task, and a setting to send pictures only when the agent asks, or never.

#### Apps and browsers

- An agent works in its own window with its own cursor while you keep using the Mac. AnyCU never moves your
  pointer.
- Windows are read as an accessibility tree and a screenshot. Every action reports what changed, and says so
  when nothing did.
- An element keeps its number while it shows the same thing, and is checked again before each action.
- With the Chrome extension, a page's button that shows only under the pointer can be clicked: AnyCU hovers over it once
  first, without moving your pointer. Without the extension such a button is refused.
- A long page reads shorter: long texts are cut and say how much is left out, while `find` searches all of them.
- Search and selection in long lists, menu bar commands, Open and Save panels, and pasting plain text,
  Markdown or HTML. A search says how many rows of a long list match, not only how many it lists; where it stopped
  before the list's end, it says "at least".
- In Finder, file operations are checked on disk. Files can't be dragged in the background. A list view is searched
  whole. An icon view shows an agent only the items on screen, so a search there counts and names the folder's other
  files and says how to reach one; in gallery and column view it sees what is on screen.
- A website opens in your default browser, unless you name another, with your sign-ins: in a browser window of the
  agent's own, which closes when the agent is done unless you used it.
- In Chrome and other Chromium browsers, the address an agent gives is the one that opens, not the browser's
  completion of it.
- A page the browser gives no content for is reported as unreadable, not shown as an empty page.
- While you are in a full-screen app or on another desktop, an agent's window of Chrome, another Chromium browser or an
  Electron app is still read as it is now, and used. There is no picture of such a window, a scroll is refused there (Chrome
  would apply it only later), and nothing is done inside a frame of its page until it shows again.
- When Chrome brings itself forward to open a page and macOS leaves your full-screen app for the desktop, AnyCU brings you
  back to your app. You still see the desktop for a second or two.
- While you are in a full-screen window of the browser the agent uses too, a page it opens brings you back to your window
  the same way. A key or a click at a position for its window would take you to that window and leave you there, so it
  is refused. Reading and filling fields still work, and buttons and links are pressed through Accessibility.
- A click on something above the visible part of a web page brings it into view first.
- A minimized window, and the windows of an app you hid, are read as they are now, and their fields can be filled. They
  take no click, key or scroll, so an agent that tries is told so and how to go on.
- With the Chrome extension, a click on a scrolled page is judged by what is under it, also below a frame of another
  site. A drag whose start is no longer what was aimed at, once its end was scrolled into view, is refused.
- With the Chrome extension, loaded from inside the app, an agent's pages are a tab group of its own, in your window
  or in one of its own. It works in them without showing them, uploads files without the Mac's file picker, answers
  page dialogs and follows pop-ups and downloads. It can also list your other tabs and work in one.
- A guide beside Chrome for adding the extension, in the setup and in Settings → Browsers.
- A guide for the two macOS permissions, Accessibility and Screen Recording, including the choice of apps in
  macOS 27.3.

#### Staying in charge

- A live Preview of the agent's window, with Pause, Take over and Stop.
- With several agents the Preview stacks their cards. Bring the pointer to it and they open beside each other: a
  live picture of each agent's window, with its own Pause and Stop.
- Pause all (⌃⌥⌘P) and Stop all (⌃⌥⌘.) from any app. Both shortcuts can be changed.
- Approvals. Balanced, the default, asks before what can't be undone: sending or posting, paying, deleting for
  good, sharing, moving or copying files to another drive, and Return where it sends a message. Ask every step
  and Autonomous are the other choices.
- An approval card names the control and, for a payment, the website. A card made small because several agents
  are working offers Review, never Allow.
- In every mode, AnyCU asks before paying, before a card number, IBAN, US Social Security number or API key is
  typed into a web page, before your clipboard is pasted, before files go to a website and before a file on
  your Mac is opened in a browser. The first two have switches.
- Sign-ins are handed to you: a card waits while you sign in. An agent can also ask you to do a step only you
  can do.
- Access levels for each app and limits for each agent.
- Terminal apps, automation tools, System Settings, Keychain, password managers, authentication dialogs and
  AnyCU itself are hidden from agents.
- In every mode, AnyCU asks before an agent types into a terminal it recognises inside an editor or a web page. This has a
  switch too.
- Several agent apps (Claude, T3 Code, OpenCode, Antigravity, Gemini, ChatGPT Atlas) are hidden too, so an
  agent can't approve its own requests. The ChatGPT app is visible only to agents signed by Anthropic.
- A list of blocked websites, also when one is shown in a frame inside another page, and an optional question before each
  new website.
- No click through a browser's "unsafe site" warning (recognised by its English wording).
- Nothing happens while the Mac is locked.
- Optional Touch ID or password before a rule is loosened.

#### Privacy

- No account and no analytics.
- Password fields are never read or typed into, and they are covered in the pictures agents get.
- Likely one-time codes, API keys, card numbers and private keys are hidden from the text agents read.
- Your clipboard stays yours: agents can't paste it with a shortcut, and it is put back after an agent copies.
- An activity log on your Mac, kept for 7 days unless you change it.
- The settings file is signed, and edits made outside AnyCU are reverted.
- Export and import of the settings as a readable file. An import shows first what changes, what that loosens and
  which keys it doesn't know. `docs/settings.md` explains every key.
- Uninstall from Settings → Advanced: disconnects every agent, takes out what AnyCU wrote for Chrome, deletes your
  settings and activity if you tick that, and moves the app to the Trash.
