# Security

AnyCU holds Accessibility and Screen Recording on your Mac, and agents act through it. A hole here matters.

AnyCU is made and maintained by Vansh ([@vanzsh](https://github.com/vanzsh)).

## Supported versions

Security fixes go into the latest release only. If you run an older one, update first.

## Report a vulnerability

Report it privately. Don't open a public issue, and don't post an exploit anywhere public.

1. Preferred: [Report a vulnerability](https://github.com/anycu/any-computer-use/security/advisories/new)
   on GitHub (the repository's Security tab).
2. If you can't use GitHub, write to anycomputeruse@gmail.com.

Please include:

- the AnyCU version (Settings → Advanced → Version) or the commit you built;
- the macOS version;
- the agent you used (Claude Code, Codex, another);
- the steps, and the page, file or app that triggers it;
- what happened, and which rule you expected to stop it.

Use a scratch account or test data. Don't send real passwords, keys or private screenshots.

## What to expect

This is a one-person project. You get an answer within a week. For anything that lets an agent get past
AnyCU's rules, you get a fix or a plan for one. Please hold the details until a fixed release is out.

## What counts

- An agent reads or uses a blocked app, or reads or acts on a blocked website.
- An action that should ask runs without an approval, or after you chose not to allow it.
- AnyCU types into a password field, or gives an agent what is in one.
- Text on a page or in an app makes AnyCU do something irreversible without asking.
- Another local program uses AnyCU's socket to answer an approval, pass as another agent or get past a rule,
  or changes AnyCU's settings without its signing key.
- A web page or another program uses AnyCU's Chrome extension.
- AnyCU acts while the Mac is locked.

A way past Stop all or Pause all counts too.

## How an update is checked

AnyCU updates itself with its installer, [install.sh](install.sh), which is compiled into the app. It trusts one thing, the
project's signing certificate, whose fingerprint is written in that script. A download is installed only if:

1. it matches the checksum of its release;
2. it is signed with that certificate and nothing in it changed since;
3. it is exactly the version AnyCU asked for, and newer than yours, so nobody can put an old version back.

This protects you against release files that somebody swapped: without the certificate's key they can't be signed. It does
not protect you against a takeover of the maintainer's GitHub account or of this repository: the key is kept as a secret of a
GitHub environment that lets it out only for a release tag the maintainer approves, and the first install trusts the script on
`main`, which names the certificate. You choose each installation: AnyCU never installs a version by itself.

To learn about a new version, AnyCU asks GitHub once a day for one small file with a number in it. You can turn that off in
Settings → General. The request carries the file's address and the name "AnyCU": not your version, no identifier, nothing about you
or your Mac. As with any request, GitHub sees the address it comes from.

AnyCU has no entitlements, so macOS refuses to load a library into it that is not Apple's own.

## Known limits

These are how AnyCU works today. A report that only restates one is not new, but a way to close one is welcome.

- **AnyCU is not a sandbox.** Its rules cover what an agent does through AnyCU. An agent with its own shell or
  file access can still use those.
- **A terminal inside another app asks only when AnyCU recognises it.** AnyCU hides terminal apps, not editors or
  web pages that have a terminal. In every mode it asks before text or keys go into one built with xterm.js: VS Code,
  Cursor, Windsurf and most web terminals. In Xcode, Zed, Sublime Text, Android Studio and the JetBrains apps, it also asks when
  the text field, or the nearest named part around it, is called "Terminal" or "Console" (English only), and when it
  can't tell what the keys go to. Not recognised: a terminal in one of those apps that is a text field without such a
  name, a native terminal in any other app, and a web terminal built with something else. Nor does AnyCU ask before a
  button, a menu command or a task that runs a command, or before text is dragged into a terminal. To rule all of it
  out, set the app to Blocked or See only in Settings → Apps.
- **Programs running as you can connect.** AnyCU's socket accepts any program running under your user
  account. The first call of a program it has not seen waits while AnyCU asks you, once, whether that program
  may use it. **A new program** (Settings → Agents) can also refuse them all, or allow them without asking.
  Connecting Claude Code, Claude or Codex in AnyCU answers that for programs signed by its maker, and for no other;
  any other agent you connect is still asked about at its first call. A program AnyCU can't identify is asked about
  each time it connects. A program without a developer signature that Apple vouches for is known by its file path, so another
  program put in that place counts as the same one. Identifying agents does not protect you from malicious software already
  running as you.
- **A build signed ad hoc can't recognise its own bridge.** That is a build from source on a Mac without a signing
  identity. Its cards name `anycu-mcp` as the program instead of the agent, it can't tell apart two programs that use the
  same agent name, and the Chrome extension can't connect to it. [CONTRIBUTING.md](CONTRIBUTING.md#signing-and-keeping-the-permissions)
  says how to make an identity.
- **With "Answers in chat" on, the agent's program answers.** AnyCU can't tell whether a person typed the yes that an app
  passes on from its chat. A hook, or an agent with a shell, can answer for you. It is on by default for questions such as
  sending, posting and deleting. In Autonomous, or for an agent you allow it for in Settings → Agents, it also covers paying,
  card numbers and keys, terminals, your clipboard, files for a website and files opened in a browser: there, such a program can
  approve its own payment. A sign-in AnyCU recognises and a new program are asked about on your Mac only. To have every
  question answered on your Mac, turn off "Answers in chat" for each agent.
- **Settings are tamper-evident, not tamper-proof.** AnyCU signs its settings file and reverts outside edits,
  but the key is a file. A program that reads the key can sign its own settings. See
  [integrity.rs](crates/anycu-runtime/src/integrity.rs).
- **Risky actions are recognised by what AnyCU can read**: labels, menu commands, the element under a click,
  what a Finder operation would do. The word lists are English only. A control with an unusual, translated or
  icon-only name may not be recognised. That goes for paying, most sign-ins and the button that goes on past a browser's
  "unsafe site" warning too.
- **A sheet in Excel and a slide in PowerPoint count as known places**, so a click on them doesn't ask. A button that runs a
  macro looks like any cell there. Files of types that can hold macros still ask, but a new document that was never saved
  doesn't, even one made from a template with macros. Excel and PowerPoint run no macro until you enable them for that document.
- **On very large pages less is recognised without the Chrome extension.** A sign-in button more than 3,000 elements away
  from its password field is not handed to you. Return in a field doesn't ask about a paying button that comes after the
  first 6,000 elements of the page.
- **Without the Chrome extension, AnyCU can't always tell which button Return presses.** A browser doesn't tell AnyCU which
  button belongs to which form. Return doesn't ask when the paying button stands outside its form and either the form has a
  name and another button of its own, or the paying button is in the page's header or navigation. Return can ask without need
  when a button such as "Subscribe" or "Donate" is on the page beside a form without a name.
- **Sensitive text is recognised by its shape, in browsers only.** AnyCU asks before card numbers, IBANs, US Social Security
  numbers and common API key shapes are typed into a web page. It doesn't recognise passport numbers or addresses, and
  it doesn't ask in other apps. A number typed in pieces is recognised from the last 256 characters sent to that field: an
  agent that types other text between the pieces and deletes it again, or sends the pieces in calls that run at the same
  time, can get one past the question.
- **A password field is known by its markup.** One that shows its text from the start, with nothing in its markup that says
  password, is read like any other text field. Without the Chrome extension only a field that the browser or app itself
  reports as a password field counts, and AnyCU remembers the last 256 it saw, for all agents together. An older one
  that the page now shows as plain text can be read.
- **The cover over a password field in a picture can be missing** in these cases:
  - without the Chrome extension, when the picture is taken within a few hundredths of a second after the browser switches
    away from a tab with a sign-in;
  - without the extension, in a tab dragged to another window, when the field is beyond the part of a long page that AnyCU
    read;
  - with the extension, when the field is in a frame from another website that is itself inside a frame from another website;
  - when only the frame with the field goes to another page and the page around it stays: the field can show for a moment.

  The covers were tested in Chrome. They were not tested in Safari, in Firefox or in a browser window that is fully hidden.
- **Without the Chrome extension, your typing can land in an agent's text box.** This can happen when you type in one window
  of a browser while an agent types into a larger text box on a page in another window of the same browser. The
  agent is told when the box doesn't hold what it typed. With the extension, text goes into the page directly.
- **With the Chrome extension, agents can see your other tabs.** An agent can list the titles and addresses of the tabs in
  your normal Chrome windows and work in one without showing it, signed in as you. Incognito tabs and tabs on Blocked
  websites are left out. AnyCU doesn't ask before an agent uses one of your tabs, unless the tab shows a file on your Mac or
  you turned on the question before a new website. What an agent does there asks as anywhere else.
- **Some settings ask less.** Under Autonomous, or in an app set to Full access, sending and deleting don't ask. Under
  Autonomous, giving files to a website doesn't either: a page that misleads the agent can then get a document from your
  Mac. Hidden files, files in a hidden folder or a Library folder, key and password stores, and files AnyCU can't name still
  ask. So do paying, sign-ins, card numbers and keys, and typing into a terminal, unless you turn that off.
- **Unattended asks nothing.** In that mode an agent pays, types into a terminal and gives any file to a website without a
  question, and no sign-in is handed to you. A page that misleads the agent meets no question there. It is off unless you
  choose it, Settings asks before turning it on, and it is a loosening (Touch ID where you turned that on). What AnyCU
  never does it doesn't do there either: blocked apps and websites, password fields, a locked Mac, a browser's warning
  about an unsafe site.
- **Text read from apps and pages is data**, but a model can still be misled by it. That is why irreversible
  actions ask.
- **Blocked websites inside other pages.** When a blocked website is shown in a frame inside another page, AnyCU leaves its
  text out, sends it no input and covers it in pictures for agents. A frame that appears in the moment between AnyCU's look
  at the page and the picture can still show. This was tested in Chrome only. The question before a new website covers frames only in the
  Chrome extension's tabs, and pictures show such a frame.
- **Some pictures are not sent.** When AnyCU can't tell where a password field or a blocked frame is, the agent gets the text
  without a picture. While any website is blocked that includes very large pages without the extension and, with it, a blocked
  frame inside a frame from another website. In an app that shows a sign-in page and then no web page again, the pictures
  of that window stay held back.
- **Secret hiding works on patterns in text.** It can miss things, and a screenshot shows what the window
  shows. What an agent reads goes to its model.
- **Releases are not notarized by Apple.** AnyCU has no Apple Developer ID. Releases are signed with the project's own
  certificate, and macOS warns when you first open a copy downloaded in a browser.
  [docs/releasing.md](docs/releasing.md#check-a-download) says how to check a download.
- **The install command and the Homebrew cask skip macOS's own check of a download.** A file fetched by `curl` carries no
  quarantine mark, and the cask takes it off, because macOS would refuse an app Apple hasn't notarized. In the install
  command the signature check against AnyCU's certificate stands in its place; its checksum comes from the same place as
  the download and only catches a damaged file. The cask checks less: only the checksum written in the cask, not the
  signature. After a cask install, [check the signature yourself](docs/releasing.md#check-a-download).
- **One signing key.** If it were stolen, its thief could sign a release that installed copies accept; if it were lost, no
  installed copy could be updated, and everybody would install again by hand and allow the permissions again. Either
  would be said at the top of the README.
- **The Chrome extension asks for Chrome's `debugger` permission.** That is how it reads a page, clicks and types in a tab
  that isn't showing, and it is why Chrome shows a "started debugging this browser" bar while an agent works. The
  extension talks only to the AnyCU app on this Mac.
- **Which agent may use which agent app.** An agent must not approve its own requests, so the apps of agent makers are hidden
  from agents. One is open to agents of another maker: the ChatGPT app, to agent programs signed by Anthropic (Claude
  Code), because a Claude session driving ChatGPT approves nothing of its own. The list is `MAKER_ALLOWED` in
  `crates/anycu-policy/src/lib.rs`; another pair is a pull request away.
- **Development builds have no rules to rely on.** `scripts/build-app.sh` with no option includes a test
  command line and test approvals that bypass them. Don't keep such a build around.

The rules AnyCU holds itself to are in [AGENTS.md](AGENTS.md), under "Product invariants".
