# AnyCU

**Computer use for any agent.**

Computer use means an AI agent works in apps the way you do: it looks at a window, clicks and types. AnyCU ("any
computer use") gives every agent that ability on your own computer, where your apps are and where you are already signed
in. Each agent gets a cursor of its own and works in the background, while you keep working.

AnyCU connects itself to 17 agents, among them Claude Code, Codex, Grok Build and Gemini CLI, and any other agent that
speaks MCP can use it. It is free and open source, for the Mac today;
[Windows and Linux are where it is going](#where-it-is-going).

> **An early release.** AnyCU lets an agent read and control your apps, signed in as you. Read
> [what it asks and never does](#what-it-asks-and-what-it-never-does) and its [limits](#limits) before you give an agent real work.

Made by [Vansh](https://github.com/vanzsh) · [MIT licence](LICENSE) · macOS 26 or later, Apple silicon ·
[Website](https://anycu.github.io/any-computer-use/)

<img src="docs/media/anycu-readme-loop.webp" width="830" alt="An animation, no sound. You ask: put the new numbers in the deck. Claude reads the total in a spreadsheet and changes the chart and the title of a slide, with a cursor of its own, while you write a report in another window: you work, it works. Four agents work in four apps, and one of them is paused with a click. Before Claude places an order, a card asks you first, and you say no. Then the names of agents: Copilot, Kiro, Devin. Computer use for any agent.">

<sub>The pictures on this page are drawn after the app; they are not screen recordings.</sub>

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/anycu/any-computer-use/main/install.sh | sh
```

[The script](install.sh) downloads the latest release, checks its checksum and AnyCU's signature, and puts the app in
`/Applications`, or in `~/Applications` if you can't write there. It never uses sudo.

The setup window then opens. It takes about two minutes: allow two permissions (control of your apps, which macOS calls
Accessibility, and Screen Recording), tick the agents you want, press Connect once.

**Or ask your agent.** Paste this into Claude Code, Codex or another agent that can use a terminal:

> Install AnyCU on this Mac with the command from https://github.com/anycu/any-computer-use#install. Read the script first and
> tell me what it does. Then tell me what I have to click myself.

**Or download it.** Get `AnyCU.dmg` from [Releases](https://github.com/anycu/any-computer-use/releases/latest) and drag
AnyCU to Applications. macOS stops the first opening with "Apple could not verify…", because AnyCU is not notarized:
it is free and has no paid Apple Developer ID. To open it:

1. Close the warning. Don't choose Move to Trash.
2. Open System Settings → Privacy & Security and scroll down to Security.
3. Click **Open Anyway** next to AnyCU, and enter your password.

The install command doesn't lead to this warning. [Any download can be checked](#update-verify-uninstall).

## Use it

Ask your agent in your own words, and name AnyCU the first time:

> Use AnyCU to open localhost:3000/contact in my browser, fill in the form with test data, and tell me which fields
> reject it.

> Use AnyCU to go through every Settings pane of the Mac app I'm building and list what looks wrong in dark mode.

While it works you see three things:

- **The agent's cursor**, in that agent's colour, on the window it works in.
- **The Preview**, a small live picture of that window, with Pause, Take over and Stop. With several agents their
  cards open beside each other when you bring the pointer to it.
- **A card** when AnyCU needs an answer, such as before the form is submitted.

<img src="docs/media/anycu-preview.png" width="640" alt="The Preview, opened: four cards, each with a live picture of a window, the agent's name in its colour, and buttons to pause and stop. Claude works in Excel, Codex in PowerPoint, Grok Build in a tab group of its own in Google Chrome, Gemini in Finder.">

## Three promises

**In the background.** The agent has a cursor of its own. AnyCU sends input to one app, never to the whole Mac, so your
pointer doesn't move. The window in front stays in front; where an app brings itself forward anyway, as Chrome does when it
opens a window, AnyCU gives the front back within moments. In a browser an agent gets a window or a tab group of its own,
and in Finder a window of its own; in another app it may work in a window you have open. If it needs the keyboard in the
app you are using, it waits until you pause typing, then gives the keyboard back. Several agents can work at once. If two
want the same window, the second waits.

**Any agent, any app.** AnyCU is one MCP server, the same for every agent. It works with apps that have a window: native
apps, Electron apps and browsers. No app needs a script or a plug-in. In a browser, agents use your own profile, so the
sites you are signed in to work.

**You stay in charge.** AnyCU asks before an action it recognises as one that can't be undone, and it hands sign-ins to
you: a card appears, the agent waits, you sign in, the agent goes on. It never types into a password field or reads one. **⌃⌥⌘P** pauses every agent and **⌃⌥⌘.** stops
every agent, from any app. Activity lists every action and decision. It is stored only on your Mac, for 7 days unless you
change that.

<img src="docs/media/anycu-asks-first.png" width="640" alt="A card over an order page. It says: Claude wants to click &quot;Place your order&quot; on shop.example.com. This may spend money or place an order. The buttons are Don't allow and Allow, and the card declines by itself after a few minutes.">

## What it asks, and what it never does

AnyCU has two kinds of rules. Some are fixed in its code and hold whatever is on the screen. Others depend on what it can
recognise in a window: a button's name, a field's markup, what a Finder command would do. The lists below say which is which,
and [Limits](#limits) says where recognition ends.

**AnyCU asks before an agent does one of these, where it recognises it:**

- sends or posts something, including Return in messaging and mail apps and in multi-line text boxes on web pages
- pays, buys, subscribes or donates
- deletes something for good (moving it to the Trash doesn't ask)
- shares something, or presses a button such as Confirm, Merge or Deploy
- copies or moves files to another drive
- gives files to a website, or opens a file on your Mac in a browser
- types a card number, IBAN, US Social Security number or API key into a web page
- types into a terminal it recognises inside another app or a web page
- pastes what you copied
- clicks a spot AnyCU can't identify

It also hands you every sign-in it recognises, and asks once before a program it has not seen may use AnyCU ("Let
\<agent\> use AnyCU?"). It doesn't ask which app or website an agent may use. A card without an answer for 5 minutes
counts as no.

**AnyCU never does these, whatever the mode and whatever you allowed:**

- move your pointer, or send input to the whole Mac instead of one app
- work while the Mac is locked
- let an agent use or see Blocked apps: terminals, automation tools, System Settings, Keychain, password managers,
  several agent apps and AnyCU itself
- type into a field it knows as a password field, or give an agent what is in one
- open a website on your Blocked websites list, read it or send it input
- connect an agent by itself: you tick each one

**And it holds these back as far as it can recognise them:**

- A password field is covered in every picture an agent gets. Where AnyCU can't tell where the field is, it sends no
  picture. [Four narrow cases](SECURITY.md#known-limits) are known in which a cover can be missing.
- A blocked website shown in a frame inside another page is left out of what an agent reads and covered in pictures.
- The button that goes on past a browser's "unsafe site" warning is refused, by its English name.

**Modes.** Balanced, the default, asks as listed above. Ask every step also asks before every click and keystroke.
Autonomous, and an app you set to Full access, ask only what every mode asks: paying, sign-ins, card numbers and keys,
typing into a terminal, your clipboard, files for a website and files opened in a browser. The first four have switches in
Settings → Approvals.

## Works with

**Agents AnyCU connects for you:** Claude Code, Codex (and ChatGPT), T3 Code, the Claude desktop app, Grok Build (once
Cursor), VS Code with Copilot, Devin Desktop (once Windsurf), Zed, OpenCode, Gemini CLI, Antigravity, Muse Code, Kiro, Amp,
Factory Droid, Warp and Cline CLI. The first three were tested with a real install; the others are set up as their makers'
documentation says ([the table](docs/agents.md) has each one's file and how far it was tried). Connecting adds an `anycu`
entry to that agent's settings. In Claude Code and Codex it also lets AnyCU's tools run without the agent's own question,
because AnyCU asks you itself, and tells AnyCU when a turn ends.

**Any other agent** that can start a local MCP server. Add this to its settings, in the form that agent uses. Settings →
Agents has it ready to copy, with the right path:

```json
{
  "mcpServers": {
    "anycu": { "command": "/Applications/AnyCU.app/Contents/MacOS/anycu-mcp" }
  }
}
```

**Browsers.** Agents use your default browser unless you name another.

- **Chrome with AnyCU's extension:** an agent's pages are a tab group of its own in your window, and it works there in
  the background. It can also attach files, answer page dialogs, follow downloads, and list your other tabs and work in
  one. You can give it a window of its own instead.
- **Chrome without the extension, Safari, Firefox:** the agent gets a browser window of its own. It closes when the agent
  is done, unless you used it.

The extension is not on the Chrome Web Store. AnyCU guides you through adding it, in Chrome's developer mode. It asks for
Chrome's `debugger` permission, which is how it works in a tab that isn't showing, so Chrome shows a "started debugging this
browser" bar while an agent works there.

**Permissions.** AnyCU needs control of your apps (macOS calls it Accessibility, or System & App Protection Override from
macOS 27.3) and Screen Recording. From macOS 27.3, macOS shows five warnings before it allows control of all apps. You can
also allow chosen apps only. Now and then macOS puts a notice of its own in front, that AnyCU "is requesting to bypass the
system private window picker". macOS shows it for any app that takes pictures of windows without asking you to pick each
one, which AnyCU does so that an agent can see the window it works in. It stays in front until you answer it.

## How it works

```mermaid
flowchart LR
  A["Your agents"] -->|MCP| B["Bridge<br/>anycu-mcp"]
  B -->|local socket| C["AnyCU<br/>rules and approvals"]
  C --> D["Engine"]
  D --> E["Your apps"]
  C -.->|cards, Preview| F["You"]
```

An agent starts a small bridge that holds no permissions and passes each call to the AnyCU app. The app checks its rules
and asks you if it must. The engine then acts through Accessibility first; where that isn't enough, it posts clicks or
keys to that one app. It reads a window as a list of its elements plus a screenshot from ScreenCaptureKit. After an
action it reports what changed, or that nothing did. All of this runs on your Mac. What an agent reads goes to its model,
as with everything else in its conversation. The core is Rust ([`crates/`](crates)), the app is
SwiftUI ([`app/`](app)).

The engine is AnyCU's own. On an M4 MacBook Air it reads a small window in about 8 ms, and a whole look with its picture
takes about a tenth of a second. The whole app is 14 MB and uses about 0.3 % of one processor core while it waits.
[docs/numbers.md](docs/numbers.md) has the command that measures this, every figure that was measured, and what the figures
don't say.

## The tools

| Tool | What it does |
| --- | --- |
| `list_apps` | Lists the apps an agent may use |
| `get_app_state` | Reads a window: its elements, numbered, and a screenshot |
| `find` | Searches the whole window, rows off screen included, or lists a menu's commands |
| `open_window` | Opens a window of the agent's own: a web page, a Finder folder or a new window |
| `click` | Clicks an element or a point, or runs a menu bar command |
| `set_value` | Sets a field, slider or checkbox, and reads it back |
| `type_text` | Types text into a field |
| `press_key` | Presses a key or a shortcut |
| `paste` | Inserts text, Markdown or HTML, and puts your clipboard back |
| `select` | Selects items in a list by name, or an option in a pop-up menu |
| `select_text` | Selects text, or places the caret beside it |
| `scroll` | Scrolls, or reads a page that loads as it scrolls to its end in one call |
| `drag` | Drags from one element or point to another |
| `perform_secondary_action` | Runs another accessibility action, such as Show Menu or Increment |
| `wait_for` | Waits for something to appear or go, or for you to do a step |
| `batch` | Runs up to 20 actions in order, each checked on its own |

## Limits

- **Macs:** Apple silicon and macOS 26 or later only.
- **Not a sandbox.** AnyCU's rules cover what an agent does through AnyCU. An agent with its own shell still has it.
- **Not every terminal inside an app is recognised.** AnyCU asks before an agent types into the terminal of VS Code,
  Cursor, Windsurf and most websites. In Xcode, Zed and JetBrains apps it depends on what the app says about its fields,
  and commands run by a button or a menu don't ask. To rule it out, set the app to Blocked or See only in Settings → Apps.
- **Risky buttons, most sign-ins and browser warnings are recognised by their English names.** A translated or icon-only
  button may not ask.
- **A password field is known by its markup.** A page that builds one as plain text can get past that.
- **Canvases** (drawing areas, timelines, video) show few elements, so agents work there from the picture.
- **A window you can't see.** While you are in a full-screen app or on another desktop, agents still read and use a window
  of Chrome, another Chromium browser or an Electron app, but there is no picture of it: canvases can't be used there, a
  page can't be scrolled, and nothing is done inside a frame of a page. A minimized window, and the windows of an app you
  hid, can be read and have their fields filled, but take no click, key or scroll. Each page an agent opens in Chrome while
  you are in a full-screen app shows you your desktop for a second or two. Every case, your own full-screen Chrome among
  them: [docs/behaviour.md](docs/behaviour.md#browsers).
- **Finder files can't be dragged in the background.** Agents copy and move them with menu commands.
- **Finder is read whole in list view only.** In icon and gallery view Finder shows an agent just the items on screen. A
  search in an icon or gallery view still counts and names the folder's other files, and tells the agent how to reach
  one (scroll, or switch its window to list view); in column view an agent works with what is on screen.
- **Pop-up windows** that a page opens can come to the front for a moment. AnyCU then gives the front back. Chrome
  also stays in front for about half a second when an agent's action there fails halfway, and after an agent
  opens a window from your own full-screen Chrome the result can say your window stayed when it left for a moment.
- **Secrets are hidden by pattern.** Likely one-time codes, keys and card numbers are taken out of the text agents read.
  This can miss some, and a screenshot shows what the window shows.
- **Not notarized by Apple.** Releases are signed with AnyCU's own certificate.

[SECURITY.md](SECURITY.md#known-limits) has the full list.

## How it is tested

Its tests start real apps, connect the way an agent does, and then look at the app and the disk to see what happened. Every
suite passes on macOS 27, on a Mac of our own, with one check skipped and two set to what AnyCU does today
([which, and why](docs/testing.md#what-isnt-tested)). Ten of them also run on GitHub's Macs, on macOS 26 and 27
([the workflow](.github/workflows/real-apps.yml)), and passed there on both before 0.1.0 came out; the others (Excel, the
Chrome extension, the installer, the update and working next to a person) were run on macOS 27 only, so macOS 26 is the
less proven of the two. The code that reads what others write is fuzzed. A tool breaks the safety rules on purpose, to see that a test notices.
[docs/testing.md](docs/testing.md) names the check behind each promise on this page, and what isn't tested.

## Settings

Set the mode, the access level of each app, the limit of each agent, Blocked websites, the Preview and the shortcuts.
Touch ID can be required before any change that loosens a rule.
[docs/settings.md](docs/settings.md) explains every setting. Settings → Advanced exports and imports them.

## Update, verify, uninstall

**Update.** AnyCU asks GitHub once a day whether there is a newer version and shows it in the menu. It installs one only
when you choose to, after checking it the way the install command does: its checksum, then AnyCU's signature. It waits
until your agents are done, then closes and opens again as the new version. A switch turns the daily check off. The
install command also updates.

**Verify.** In the folder with the files from [Releases](https://github.com/anycu/any-computer-use/releases/latest),
`SHA256SUMS` included: check the checksum, then that GitHub built the file from this repository (this needs the
[GitHub CLI](https://cli.github.com)), then who signed the installed app:

```bash
shasum -a 256 --ignore-missing -c SHA256SUMS
gh attestation verify AnyCU.dmg --repo anycu/any-computer-use
codesign --verify --deep --strict /Applications/AnyCU.app && codesign -d -r- /Applications/AnyCU.app
```

The last line must be exactly this:

```
designated => identifier "io.github.anycu.mac" and certificate leaf = H"82aaf162e11dd091f5639e553b9ae6100330290e"
```

[docs/releasing.md](docs/releasing.md#check-a-download) explains each check.

**Uninstall.** Settings → Advanced → **Uninstall AnyCU…** disconnects every agent, removes what AnyCU wrote into other
tools' settings, and moves the app to the Trash. Tick "Also delete my settings and activity" to delete those too. What
remains is yours to remove: the `.anycu-backup` copies beside your agents' settings files, the extension in Chrome, and
AnyCU in the two permission lists in System Settings → Privacy & Security.

## FAQ

### How is AnyCU different from the computer use built into ChatGPT, Codex or Claude?

ChatGPT, Codex and Claude have computer use of their own, for their own assistant. AnyCU is a separate, open-source layer
that any agent can use through MCP. Every agent connected to AnyCU gets the same tools, under the same rules and the same
Stop all shortcut.

### Is AnyCU safe to give these permissions?

AnyCU's permissions let it read and control the apps on a Mac, so it is a real decision. AnyCU asks before what can't be
undone, never types passwords, hides terminals and password managers from agents, and logs every action on the Mac. AnyCU
is not a sandbox, and Apple has not checked it. The source code is public, its known limits are in
[SECURITY.md](SECURITY.md#known-limits), and every release can be verified.

### Does AnyCU send my data anywhere?

AnyCU has no account, no analytics and no server. It runs on the Mac, and its only request of its own is the daily update
check to GitHub, which can be turned off. What an agent reads through AnyCU goes to that agent's model provider, such as
Anthropic or OpenAI.

### How do I stop an agent?

Press ⌃⌥⌘. to stop every agent that uses AnyCU, from any app, or ⌃⌥⌘P to pause them. The Preview and AnyCU's menu bar icon
can stop one agent alone. A stopped agent can't use AnyCU again until you resume it or it restarts. What it already did is
not undone.

## Where it is going

Every agent should be able to work on the computer its person already uses, with their apps and their sign-ins, under
rules that person can read. That takes a layer that belongs to no model maker: open, so that anyone can check how an agent
is let into their computer; local, so that their apps and their sign-ins stay where they are; and the same for every
agent.

AnyCU is that layer for the Mac today. Next:

- **Windows and Linux.** The rules (what asks, what never happens) are plain Rust with no macOS in them. The engine under
  them is written for each system: UI Automation on Windows, AT-SPI on Linux. Help with either counts most.
- **More apps that work well.** Canvases, timelines and apps that say little about their windows.
- **More agents tested with a real install**, beyond the three of today.

## Build from source

This needs Xcode 26 or later and [rustup](https://rustup.rs):

```bash
git clone https://github.com/anycu/any-computer-use && cd any-computer-use
scripts/build-app.sh --install    # builds a release build and puts it in /Applications
```

A build of your own is not signed with AnyCU's certificate. Without a signing identity of your own macOS asks for the
permissions again after every build, and the Chrome extension can't connect to it. It also looks for updates like any
copy, and an update replaces it with the official release: turn that off in Settings → General if you want to keep yours.

[CONTRIBUTING.md](CONTRIBUTING.md) covers signing, tests and development builds.

## Contributing and security

**Questions and ideas** go to [Discussions](https://github.com/anycu/any-computer-use/discussions), something that is
broken to an [issue](https://github.com/anycu/any-computer-use/issues/new/choose), and an app that doesn't work with AnyCU
to the [app compatibility form](https://github.com/anycu/any-computer-use/issues/new?template=app-compatibility.yml).
A security hole goes in none of them: [SECURITY.md](SECURITY.md) says how to report one in private.

To change the code, start with [CONTRIBUTING.md](CONTRIBUTING.md). The rules the code must keep are in
[AGENTS.md](AGENTS.md), and how each feature behaves is in [docs/behaviour.md](docs/behaviour.md).

## Licence and credits

[MIT](LICENSE). AnyCU is made by Vansh ([@vanzsh](https://github.com/vanzsh)). Its background input techniques are adapted from
[Cua Driver](https://github.com/trycua/cua) and [yabai](https://github.com/koekeishiya/yabai), both MIT. See
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
