# Releases

A release is made by GitHub Actions from a tag, as a draft. Nothing is public until a person publishes the
draft. AnyCU is for Macs with Apple silicon only, so every file is.

| File | For |
|---|---|
| `AnyCU.dmg` | people who download in a browser |
| `AnyCU.zip` | `install.sh` and the updater in the app |
| `VERSION` | installed copies, once a day: the number of this version |
| `anycu.rb` | the Homebrew tap: the cask of this version |
| `SHA256SUMS` | checking the others |

The names carry no version, so `releases/latest/download/AnyCU.dmg` is always the newest release.

## Once, before the first release

The workflow signs with the maintainer's `AnyCU` identity. It lives in two secrets of a GitHub environment named `release`,
which lets them out only for a `v*` tag and only after the maintainer approves the run. So no pull request, no other workflow and
no one else who may push can sign as AnyCU. Environments are free for public repositories. Make it once:

```bash
R=<owner/repository>
gh api -X PUT "repos/$R/environments/release" --input - <<EOF
{"reviewers": [{"type": "User", "id": $(gh api user --jq .id)}],
 "deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
EOF
gh api -X POST "repos/$R/environments/release/deployment-branch-policies" -f name='v*' -f type=tag
```

Then, on the Mac that has the identity (the script stops if one of the two rules is missing):

```bash
scripts/release-setup.sh "$R" --dry-run   # says what it will do
scripts/release-setup.sh "$R"
```

Keep a backup of the identity. `install.sh` accepts only its certificate, and macOS ties the user's permissions
to it: a release signed with another one can't replace the installed app without asking for everything again.

## Which number

AnyCU follows [Semantic Versioning](https://semver.org). A version belongs to a release, not to a pull request:
changes land on `main` under `## [Unreleased]` in `CHANGELOG.md`, and the number is chosen when a release is made,
from what that section holds.

| The release holds | Number | Example |
|---|---|---|
| Fixes only | patch | 0.1.0 → 0.1.1 |
| A new feature, a new setting, or a change in how something behaves | minor | 0.1.1 → 0.2.0 |
| A fix for a security hole or for lost work | patch, the same day | 0.2.0 → 0.2.1 |

While the first number is 0, a minor release may also change behaviour people rely on; the changelog says so
under "Changed". 1.0.0 comes once, when the promises in the README are ones the project keeps across releases.
A version for testers is a pre-release: `0.2.0-beta.1`.

## Make a release

1. Set `version` in `Cargo.toml` (`1.2.3`, or `1.2.3-beta.1`), run `cargo check` so `Cargo.lock` follows, and
   give the version its own section in `CHANGELOG.md`: `## [1.2.3] - 2027-01-31`, with its headline and summary
   ("The page of a release", below). That section becomes the page of the release.
2. Test what the release changes, on an idle Mac. A release whose changes sit in one part of AnyCU runs
   `scripts/check.sh --smoke` and the suites that cover that part, each once (`AGENTS.md`, Verify, names them). A release
   that reaches across the core, or one you are unsure about, runs everything: `scripts/check.sh --release`.
3. Commit, then tag that commit and push the tag: `git tag v1.2.3 && git push origin v1.2.3`.
4. Approve the run: GitHub asks you on the workflow's page. It then builds the files and makes a draft on the Releases page. A run
   that got no Mac within a quarter of an hour is cancelled: start it again ("Re-run failed jobs") and approve again. It fails if the tag, the
   version in `Cargo.toml` and the changelog don't agree, or if a secret is missing. A version with
   a hyphen becomes a pre-release, which `install.sh`, the `latest` links and so installed copies skip. The app
   itself shows only the number: someone who has `1.2.3-beta.1` is not offered `1.2.3`, so give the final one a higher number.
5. Check the draft (below), then publish it. From that moment every installed copy finds it within a day
   and offers it. Its text can still be edited afterwards; its files and its tag can't, and a deleted release's tag
   can never be used again.
6. Give the new cask to the Homebrew tap (below). Not for a pre-release.
7. Set `version` to the next one with `-dev` (`1.2.4-dev`).

To try the workflow without a release, push to the branch `ci/release-test`. The files are kept on the
workflow's page for three days. They are always signed with a throwaway identity, never with AnyCU's, and their
names say `TEST`: anyone signed in to GitHub can download them from a public repository, so `install.sh` must refuse
them.

A release is built with Xcode 27.3 on GitHub's `xcode-27` image, because that is what AnyCU is developed and tested
with: another Xcode gives a build nobody has tried, and macOS may treat it differently. If the image drops that version, the
workflow stops and lists the ones it has. `release.yml` keeps `macos-26` with Xcode 26.6 as a fallback, one line to
switch to.

To make the files on your own Mac: `scripts/release.sh 1.2.3`, in `dist/release/`.

## Homebrew

`packaging/homebrew/anycu.rb` is the cask, with placeholders for the version and the checksum. `scripts/release.sh` fills them in for
the zip it made, so the finished `anycu.rb` is one of the files of the release. It goes into a repository of its own named
`homebrew-tap`, as `Casks/anycu.rb`. After the release is published, in a checkout of that repository:

```bash
gh release download v1.2.3 --repo anycu/any-computer-use --pattern anycu.rb --dir Casks --clobber
brew style Casks/anycu.rb
git commit -am "AnyCU 1.2.3" && git push
```

People then install it with `brew install --cask anycu/tap/anycu`.

- AnyCU isn't notarized, so the cask takes off the quarantine mark after installing, and says so. Homebrew checks the zip against the
  checksum in the cask first; it doesn't check AnyCU's signature, as the install command does.
- AnyCU updates itself, and the cask says that too (`auto_updates`): `brew upgrade` leaves it alone unless it is asked for by name or with `--greedy`.
- Homebrew won't install over a copy that the install command put in `/Applications`; it says so and stops.
- `brew uninstall` can't take AnyCU out of the agents' settings. "Uninstall AnyCU…" in AnyCU's settings does; the cask says to
  use it first.

## MCP Registry

`packaging/mcp-registry/server.json` is AnyCU's entry in the [official MCP Registry](https://registry.modelcontextprotocol.io). The server
is inside the app, so the entry has no package, only the address of the install instructions. Set `version` in it to that of the
release, then publish it with the registry's own tool, `mcp-publisher`, from that folder. The name begins with
`io.github.anycu`, which only an owner of the organisation may use. The usual sign-in in the browser can't prove that at present, so use a
token with the scope `read:org` and nothing else ([why](https://modelcontextprotocol.io/registry/authentication)):

```bash
mcp-publisher login github --token <token>
mcp-publisher publish
```

A version can't be published twice. The entry only needs a new one when its text or address changes.

## Trying an update by hand

`scripts/check.sh update` tries an update in a temporary folder. What it can't try is a copy in `/Applications` that came from the
internet: macOS protects those (App Management), and nobody has seen yet what it says to an app that replaces itself. Do this
on a Mac or a user account that has never had AnyCU, with two real releases, for example `v1.0.0` and `v1.0.1`. The second only
needs a higher number. Publish the first, do steps 1 to 3, then publish the second.

| Do | You must see |
|---|---|
| 1. In Terminal, run the install command from the README. | "Installed /Applications/AnyCU.app" (`~/Applications` on a standard account). AnyCU opens its setup. |
| 2. Finish the setup: allow both permissions, connect one agent, give it a small task. | The agent works in an app. |
| 3. Settings → General → Updates → Check Now. | "AnyCU 1.0.0 is the newest version." The row says "Last checked: Today at …". |
| 4. Publish the second release. Check Now again. | "AnyCU 1.0.1 is available", with "You have 1.0.0." and three buttons. |
| 5. What's New. | The page of that release opens. |
| 6. Open the menu bar menu. | The icon has a small dot. The first line is "Update to 1.0.1…"; "Check for Updates…" is gone. |
| 7. Give the agent a task of a minute or two. While it works, choose "Update to 1.0.1…", then Update and Relaunch. | "AnyCU updates when your agents are done". The agent goes on. |
| 8. Wait until the task ends. Keep watching the screen. | The menu says "Downloading AnyCU 1.0.1…" for a moment. The icon goes away and comes back within seconds. No question by macOS. |
| 9. AnyCU menu → About AnyCU. | 1.0.1. |
| 10. Settings → General, then give the agent another task. | The setup did not come back, both permissions are still allowed, the agent works without being connected again. An agent that was open the whole time may first need a restart. |

**If macOS stops it**, step 8 looks different. Write down every notification word for word; App Management says something like
""AnyCU" was prevented from modifying apps on your Mac". Note which program it names, `AnyCU` or `sh`. AnyCU then opens again as 1.0.0 and
says "AnyCU was not updated", with "macOS did not let AnyCU be replaced. Allow AnyCU in System Settings > Privacy & Security > App
Management, then update again." and the install command. Try both: allow it and update again, and on another account run the
command in Terminal. If macOS asks a question instead of refusing, note it, answer Allow, and see whether the update goes on.

**If AnyCU doesn't come back** at all: is `/Applications/AnyCU.app` there, and which version is it (Finder → Get Info)? Open it by hand. The
file `~/Library/Application Support/AnyCU/v2/update-failed` holds the reason if there was one.

## The page of a release

A release's page is read by people who decide whether to install or update. It is written once, as the version's section
of `CHANGELOG.md`, and the workflow makes the page from it. Every release has the same parts in the same order:

| Part | In `CHANGELOG.md` | Rule |
|---|---|---|
| Headline | The first line, all of it in bold: `**Answer from your chat**` | What this version is about for someone who uses AnyCU, in six words or fewer, no full stop. A release of fixes only: `**Fixes for Chrome and Finder**`. The workflow stops without one. |
| Summary | The paragraph after it | One or two sentences. What you can do now that you couldn't before. |
| Notice | `> [!IMPORTANT]` and a line starting with `> ` | Only when someone must do something after updating, or loses something they relied on. Most releases have none. |
| Changes | `### Security`, `### Added`, `### Changed`, `### Fixed`, `### Removed`, in this order, only those that have entries | One entry per thing a user notices. |
| Install, Verify, all changes | Not in the changelog | The workflow writes them, the same every time. |

An entry:

```markdown
- **Mail.** Writing a mail no longer asks before every Return. The Send button still asks.
  ([#26](https://github.com/anycu/any-computer-use/pull/26))
  - A detail that only some readers need goes one level below.
```

- It opens with two or three words in bold: the name of what is new under Added, the part of AnyCU it is about under the
  others (Mail, Codex, Chrome, Finder, Updates, Settings…). Someone looking for one thing finds it without reading the rest.
- It says what is different now, in the present tense, not how the fault was found.
- It ends with the pull request that made it. A change by someone outside the project ends with `Thanks @name.`: GitHub
  then shows them on the page.
- A section with more than seven entries is grouped under `####` headings: Agents, Apps and browsers, Staying in charge,
  Privacy, Install and updates.
- A picture only where the change is something you see, one for each such entry, drawn by `--render-ui` or taken of a
  test page: never of anybody's own screen.
- No emoji in headings, no counts of commits, nothing about how the version was made (`AGENTS.md`, Conventions).

## Before you publish a draft

1. Download the files (`gh release download v1.2.3 --dir release-check`) and run the checks below on them.
2. Download the dmg in a browser, and open the app from it on a Mac, or a user account, that has never had AnyCU. Go through the setup.
3. Update an installed copy, and see that it keeps its permissions:

   ```bash
   ANYCU_RELEASE_BASE="file://$PWD/release-check" sh install.sh
   ```

4. `VERSION` is this version's number and nothing else. Every copy of AnyCU believes it.
5. Read the text of the release. If it has no malware scan link, add one (below).

## Check a download

Anyone can do this. Run it in the folder with the files.

**The checksum.** Every file you have must say `OK`:

```bash
shasum -a 256 --ignore-missing -c SHA256SUMS
```

**Where it was built.** This proves that GitHub built the file from this repository. It needs the
[GitHub CLI](https://cli.github.com), and works for 0.2.0 and every release after it:

```bash
gh attestation verify AnyCU.dmg --repo anycu/any-computer-use
```

**Who signed it.** For the installed app, or the one in the opened dmg:

```bash
codesign --verify --deep --strict /Applications/AnyCU.app && codesign -d -r- /Applications/AnyCU.app
```

The last line must be exactly this. The long number is AnyCU's certificate, the same in every release:

```
designated => identifier "io.github.anycu.mac" and certificate leaf = H"82aaf162e11dd091f5639e553b9ae6100330290e"
```

The certificate is the project's own. AnyCU is not notarized by Apple, so macOS stops the first opening of a copy
downloaded in a browser ("Apple could not verify…"). The install command avoids that: `curl` does not add the
mark that makes macOS ask.

**Malware scan.** Upload `AnyCU.dmg` at [virustotal.com](https://www.virustotal.com), or open
`https://www.virustotal.com/gui/file/<sha256>` with the checksum from `SHA256SUMS`. With the secret `VT_API_KEY`
set, the workflow does this and puts the link in the draft.
