# AnyCU

**Computer use for any agent.**

[![Stars](https://img.shields.io/github/stars/anycu/any-computer-use?style=flat&label=stars)](https://github.com/anycu/any-computer-use/stargazers)
[![MIT licence](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)
[![macOS 26 or later](https://img.shields.io/badge/macOS-26%2B%2C%20Apple%20silicon-black)](#works-with)
[![Website](https://img.shields.io/badge/website-anycu-3D5AFE)](https://anycu.github.io/any-computer-use/)

AnyCU gives any AI agent a cursor of its own on your Mac. The agent works in your apps and your browser, where you are
already signed in, in the background, while you keep working. Free and open source.

Built by [Vansh](https://github.com/vanzsh), who uses it every day.

<img src="docs/media/anycu-readme-loop.webp" width="830" alt="An animation, no sound. You ask: put the new numbers in the deck. Claude reads the total in a spreadsheet and changes the chart and the title of a slide, with a cursor of its own, while you write a report in another window: you work, it works. Four agents work in four apps, and one of them is paused with a click. Before Claude places an order, a card asks you first, and you say no. Then the names of agents: Copilot, Kiro, Devin. Computer use for any agent.">

**14 MB** · **a tenth of a second** to look at a window · **no account, no analytics, no server** · **17 agents and 16
tools** out of the box

## Quick start

1. **Install.** In Terminal:

   ```bash
   curl -fsSL https://raw.githubusercontent.com/anycu/any-computer-use/main/install.sh | sh
   ```

2. **Set up.** A window opens. Allow two permissions (control of your apps, which macOS calls Accessibility, and Screen
   Recording), tick the agents you want, press Connect. About two minutes.
3. **Ask your agent**, in a new session, and name AnyCU the first time.

## What to ask it

> Use AnyCU to open localhost:3000/contact in my browser, fill in the form with test data, and tell me which fields
> reject it.

> Read last week's visits and sign-ups in our analytics dashboard and put them into the Monday slides.

> Download this month's invoices from the sites I'm signed in to and sort them into folders by supplier.

> Go through my Downloads folder and move every file into a folder for its kind.

While it works you see the agent's cursor on its window, a small live Preview with Pause, Take over and Stop, and a card
whenever AnyCU needs your answer. **⌃⌥⌘.** stops every agent, from any app.

<img src="docs/media/anycu-preview.png" width="640" alt="The Preview, opened: four cards, each with a live picture of a window, the agent's name in its colour, and buttons to pause and stop. Claude works in Excel, Codex in PowerPoint, Grok Build in a tab group of its own in Google Chrome, Gemini in Finder.">

## Why

The good computer use is built into one maker's assistant and works only there. I didn't want that limit. I wanted to
take computer use with me to whichever agent I use next, at the same standard: the interface, the safety, the speed, the
features. And I wanted the agent to come to me, into the browser and the apps I am already signed in to, instead of
setting up a second computer for it.

I run my own work through AnyCU: development, marketing, administration, and the chores I can't be bothered to do. It is
for anyone who wants that, a developer, a marketer or a designer.

Computer use is young, and most of it is still to be invented. AnyCU is open so that anyone can use it, check it and
take it further. If you want to help, [start here](#contributing).

## What you get

- **It works in the background.** Each agent has a cursor of its own. AnyCU sends input to one app, never to the whole
  Mac, so your pointer doesn't move and your window stays in front. Several agents work at once.
- **Any agent, any app.** One MCP server, the same for every agent. It works with apps that have a window: native apps,
  Electron apps and browsers. No app needs a script or a plug-in.
- **Your browser, your sign-ins.** Agents use your own browser profile, in a window of their own, or in a tab group in
  your window with AnyCU's Chrome extension.
- **You stay in charge.** AnyCU asks before what can't be undone and hands every sign-in to you. **⌃⌥⌘P** pauses every
  agent, **⌃⌥⌘.** stops them.
- **You see everything.** A live Preview of each agent's window, and Activity: every action and decision, and about how
  many tokens each task cost. It is stored only on your Mac.

<img src="docs/media/anycu-asks-first.png" width="640" alt="A card over an order page. It says: Claude wants to click &quot;Place your order&quot; on shop.example.com. This may spend money or place an order. The buttons are Don't allow and Allow, and the card declines by itself after a few minutes.">

## What it asks, and what it never does

**It asks before an agent does one of these, where it recognises it:**

- sends or posts something
- pays, buys, subscribes or donates
- deletes something for good
- shares something, or presses a button such as Confirm, Merge or Deploy
- gives files to a website, or copies them to another drive
- types a card number or an API key into a web page, or types into a terminal
- pastes what you copied

Sign-ins are yours: a card appears, the agent waits, you sign in, the agent goes on.

**It never, whatever the mode:**

- moves your pointer
- works while the Mac is locked
- types into a field it knows as a password field, or gives an agent what is in one
- lets an agent use or see terminals, System Settings, Keychain or password managers
- opens a website you blocked
- connects an agent by itself: you tick each one

Four modes set how often it asks: Balanced (the default), Ask every step, Autonomous, which asks before paying and
little else, and Unattended, which asks nothing and is yours to turn on at your own risk. [Every rule in full](docs/rules.md), and [every setting](docs/settings.md).

## Works with

**Agents.** AnyCU connects 17 for you: Claude Code, Codex (and ChatGPT), T3 Code, the Claude desktop app, Grok Build, VS Code
with Copilot, Devin Desktop, Zed, OpenCode, Gemini CLI, Antigravity, Muse Code, Kiro, Amp, Factory Droid, Warp and Cline CLI
([how each is set up and tested](docs/agents.md)). Any other agent that can start a local MCP server uses this, in the
form it expects:

```json
{
  "mcpServers": {
    "anycu": { "command": "/Applications/AnyCU.app/Contents/MacOS/anycu-mcp" }
  }
}
```

**Apps.** Any app with a window: native apps, Electron apps and browsers.

**Macs.** Apple silicon, macOS 26 or later. [Windows and Linux are next](#where-it-is-going).

## Install

[The script](install.sh) of the command above downloads the latest release, checks its checksum and AnyCU's signature, and puts
the app in `/Applications`, or in `~/Applications` if you can't write there. It never uses sudo. Two other ways:

- **Ask your agent.** Paste this into Claude Code, Codex or another agent that can use a terminal:

  > Install AnyCU on this Mac with the command from https://github.com/anycu/any-computer-use#install. Read the script first and
  > tell me what it does. Then tell me what I have to click myself.

- **Download it.** Get `AnyCU.dmg` from [Releases](https://github.com/anycu/any-computer-use/releases/latest) and drag AnyCU to
  Applications. macOS stops the first opening with "Apple could not verify…": close the warning, open System Settings →
  Privacy & Security, and click **Open Anyway**.

AnyCU looks for a newer version once a day and installs one only when you choose it in its menu.
[Any download can be checked](docs/releasing.md#check-a-download). To remove it: Settings → Advanced → **Uninstall AnyCU…**,
which also takes it out of your agents' settings.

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
what changed, or that nothing did. All of this runs on your Mac. What an agent reads goes to its model, as with
everything else in its conversation.

The core is Rust ([`crates/`](crates)), the app is SwiftUI ([`app/`](app)). Agents get [16 tools](docs/tools.md).
[How the numbers were measured](docs/numbers.md).

Its tests start real apps, connect the way an agent does, and then look at the app and the disk to see what happened.
[docs/testing.md](docs/testing.md) names the check behind each promise on this page, on which macOS it ran, and what isn't tested.

## Security

AnyCU lets an agent read and control your apps, signed in as you. Three things to know before you give one real work:

- **It is not a sandbox.** Its rules cover what an agent does through AnyCU. An agent with its own shell still has it.
- **It recognises risky actions by what a window says**, in English. A translated or icon-only button may not ask.
- **Releases are signed with AnyCU's own certificate**, not notarized by Apple.

You choose the mode, the apps and the task, and what an agent does with them is your responsibility. AnyCU comes without
warranty, as the [licence](LICENSE) says. [Every known limit](docs/limits.md) ·
[where the safety rules end, and how to report a hole](SECURITY.md)

## Where it is going

Every agent should be able to work on the computer its person already uses, with their apps and their sign-ins, under
rules that person can read. That takes a layer that belongs to no model maker: open, local, and the same for every agent.

AnyCU is that layer for the Mac today. Next:

- **Windows and Linux.** The rules (what asks, what never happens) are plain Rust with no macOS in them. The engine under
  them is written for each system: UI Automation on Windows, AT-SPI on Linux. Help with either counts most.
- **More apps that work well.** Canvases, timelines and apps that say little about their windows.
- **More agents and more tools**, each tested with a real install.

## Build from source

This needs Xcode 26 or later and [rustup](https://rustup.rs):

```bash
git clone https://github.com/anycu/any-computer-use && cd any-computer-use
scripts/build-app.sh --install    # builds a release build and puts it in /Applications
```

A build of your own is not signed with AnyCU's certificate, and an update replaces it with the official release unless you
turn updates off. [CONTRIBUTING.md](CONTRIBUTING.md) covers signing, tests and development builds.

## Contributing

Contributors are welcome, most of all for Windows, Linux and apps that don't work well yet.

**Questions and ideas** go to [Discussions](https://github.com/anycu/any-computer-use/discussions), something that is
broken to an [issue](https://github.com/anycu/any-computer-use/issues/new/choose), and an app that doesn't work with AnyCU
to the [app compatibility form](https://github.com/anycu/any-computer-use/issues/new?template=app-compatibility.yml).
A security hole goes in none of them: [SECURITY.md](SECURITY.md) says how to report one in private.

To change the code, start with [CONTRIBUTING.md](CONTRIBUTING.md). The rules the code must keep are in
[AGENTS.md](AGENTS.md), and how each feature behaves is in [docs/behaviour.md](docs/behaviour.md).

## Licence

[MIT](LICENSE). Built by Vansh ([@vanzsh](https://github.com/vanzsh)). [Third-party notices](THIRD_PARTY_NOTICES.md).
