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

## Quick start

1. **Install.** In Terminal:

   ```bash
   curl -fsSL https://raw.githubusercontent.com/anycu/any-computer-use/main/install.sh | sh
   ```

2. **Set up.** A window opens. Allow two permissions (control of your apps, which macOS calls Accessibility, and Screen
   Recording), tick the agents you want, press Connect. About two minutes.
3. **Ask your agent**, in a new session, and name AnyCU the first time:

   > Use AnyCU to open localhost:3000/contact in my browser, fill in the form with test data, and tell me which fields
   > reject it.

While it works you see the agent's cursor on its window, a small live Preview with Pause, Take over and Stop, and a card
whenever AnyCU needs your answer. **⌃⌥⌘.** stops every agent, from any app.

<img src="docs/media/anycu-preview.png" width="640" alt="The Preview, opened: four cards, each with a live picture of a window, the agent's name in its colour, and buttons to pause and stop. Claude works in Excel, Codex in PowerPoint, Grok Build in a tab group of its own in Google Chrome, Gemini in Finder.">

## Install

[The script](install.sh) of the command above downloads the latest release, checks its checksum and AnyCU's signature, and puts
the app in `/Applications`, or in `~/Applications` if you can't write there. It never uses sudo. Two other ways:

- **Ask your agent.** Paste this into Claude Code, Codex or another agent that can use a terminal:

  > Install AnyCU on this Mac with the command from https://github.com/anycu/any-computer-use#install. Read the script first and
  > tell me what it does. Then tell me what I have to click myself.

- **Download it.** Get `AnyCU.dmg` from [Releases](https://github.com/anycu/any-computer-use/releases/latest) and drag AnyCU to
  Applications. macOS stops the first opening with "Apple could not verify…", because AnyCU has no paid Apple Developer ID
  and so is not notarized. Close the warning, open System Settings → Privacy & Security, and click **Open Anyway**.

AnyCU looks for a newer version once a day and installs one only when you choose it in its menu.
[Any download can be checked](docs/releasing.md#check-a-download). To remove it: Settings → Advanced → **Uninstall AnyCU…**,
which also takes it out of your agents' settings.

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
Settings → Approvals; [docs/settings.md](docs/settings.md) explains every setting.

## Works with

**Agents.** AnyCU connects 17 for you: Claude Code, Codex (and ChatGPT), T3 Code, the Claude desktop app, Grok Build, VS Code
with Copilot, Devin Desktop, Zed, OpenCode, Gemini CLI, Antigravity, Muse Code, Kiro, Amp, Factory Droid, Warp and Cline CLI.
The first three were tested with a real install; the others are set up as their makers' documentation says
([the table](docs/agents.md)). Any other agent that can start a local MCP server uses this, in the form it expects:

```json
{
  "mcpServers": {
    "anycu": { "command": "/Applications/AnyCU.app/Contents/MacOS/anycu-mcp" }
  }
}
```

**Apps.** Any app with a window: native apps, Electron apps and browsers. Agents use your default browser, in a window of
their own. With AnyCU's Chrome extension they work in a tab group in your window instead, also in tabs that aren't showing;
the extension is added in Chrome's developer mode and asks for Chrome's `debugger` permission.

**Macs.** Apple silicon, macOS 26 or later.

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
and asks you if it must. The engine, AnyCU's own, then acts through Accessibility first; where that isn't enough, it posts
clicks or keys to that one app. It reads a window as a list of its elements plus a screenshot, and after an action it reports
what changed, or that nothing did. All of this runs on your Mac: no account, no analytics, no server. What an agent reads
goes to its model, as with everything else in its conversation.

The core is Rust ([`crates/`](crates)), the app is SwiftUI ([`app/`](app)). Agents get [16 tools](docs/tools.md). The whole
app is 14 MB, and a look at a window with its picture takes about a tenth of a second ([how that was measured](docs/numbers.md)).

Its tests start real apps, connect the way an agent does, and then look at the app and the disk to see what happened.
[docs/testing.md](docs/testing.md) names the check behind each promise on this page, on which macOS it ran, and what isn't tested.

## Limits

- **Not a sandbox.** AnyCU's rules cover what an agent does through AnyCU. An agent with its own shell still has it.
- **Recognition is in English.** Risky buttons, most sign-ins and browser warnings are known by their English names. A
  translated or icon-only button may not ask.
- **Not every terminal inside an app is recognised**, and a password field is known by its markup.
- **Secrets are hidden by pattern.** This can miss some, and a screenshot shows what the window shows.
- **Chrome can come to the front for a moment** when a page opens a window, and for about half a second when an agent's
  action there fails halfway. AnyCU then gives the front back.
- **Some windows give less:** canvases, a window on another desktop or behind a full-screen app, Finder outside list view.
- **Not notarized by Apple.** Releases are signed with AnyCU's own certificate.

Every limit in full: [docs/limits.md](docs/limits.md) for what it can't do, [SECURITY.md](SECURITY.md#known-limits) for where
its safety rules end.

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

A build of your own is not signed with AnyCU's certificate, and an update replaces it with the official release unless you
turn updates off. [CONTRIBUTING.md](CONTRIBUTING.md) covers signing, tests and development builds.

## Contributing and security

**Questions and ideas** go to [Discussions](https://github.com/anycu/any-computer-use/discussions), something that is
broken to an [issue](https://github.com/anycu/any-computer-use/issues/new/choose), and an app that doesn't work with AnyCU
to the [app compatibility form](https://github.com/anycu/any-computer-use/issues/new?template=app-compatibility.yml).
A security hole goes in none of them: [SECURITY.md](SECURITY.md) says how to report one in private.

To change the code, start with [CONTRIBUTING.md](CONTRIBUTING.md). The rules the code must keep are in
[AGENTS.md](AGENTS.md), and how each feature behaves is in [docs/behaviour.md](docs/behaviour.md).

## Licence

[MIT](LICENSE). Made by Vansh ([@vanzsh](https://github.com/vanzsh)). [Third-party notices](THIRD_PARTY_NOTICES.md).
