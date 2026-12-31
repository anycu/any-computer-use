# Contributing to AnyCU

Thank you for helping. Bug reports, reports about apps that don't work, fixes and documentation are all useful.

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md). Report security problems privately,
as [SECURITY.md](SECURITY.md) describes, never in a public issue.

## Who decides

Vansh ([@vanzsh](https://github.com/vanzsh)) maintains AnyCU, reviews pull requests and merges them.

- Keep pull requests small and about one thing.
- For anything large (a new feature, a new tool, a change to what asks for approval), open an issue or a
  discussion first, so you don't write something that can't be merged.
- English only, in code, documents and issues.

## Build and check

You need a Mac with Apple silicon, macOS 26 or later, Xcode 26 or later and [rustup](https://rustup.rs), which
installs the Rust version in `rust-toolchain.toml` by itself. Releases and the checks on GitHub use Xcode 27.3.

```bash
git clone https://github.com/anycu/any-computer-use && cd any-computer-use
scripts/check.sh --quick    # formatting, rules, clippy, unit tests: what CI runs, less one test only CI may run
scripts/build-app.sh        # builds dist/AnyCU.app, for the end-to-end suites
```

`dist/AnyCU.app` is a development build. It has the app's permissions without its rules (a test command line,
test approvals), so delete it when you are done. To use your own build, make the one people get:
`scripts/build-app.sh --release` puts it in `dist/release/`, and `--install` also installs it in `/Applications`.

`scripts/dev-env.sh`, which the scripts load, also knows a disk image the maintainer builds on. Without that
image it changes nothing on your Mac: builds go to `target/` and `app/.build/`.

### Signing, and keeping the permissions

Without a signing identity the scripts sign ad hoc. That works, with three costs:

- macOS sees every build as a new app, and asks for Accessibility and Screen Recording again.
- AnyCU recognises its own bridge (`anycu-mcp`) by the certificate, so approval cards show the bridge as the
  program, instead of the agent that started it.
- The Chrome extension can't connect, for the same reason: it talks to AnyCU through that bridge.

A self-signed identity of your own, named `AnyCU`, ends all three. Make it once, in an empty folder:

```bash
/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=AnyCU" -addext "keyUsage=critical,digitalSignature" -addext "extendedKeyUsage=critical,codeSigning" -keyout key.pem -out cert.pem
/usr/bin/openssl pkcs12 -export -inkey key.pem -in cert.pem -out anycu.p12 -passout pass:anycu
security import anycu.p12 -k ~/Library/Keychains/login.keychain-db -P anycu -T /usr/bin/codesign
```

Then delete the three files: they hold the private key. `scripts/build-app.sh` finds the identity by its name;
the first time, macOS asks whether `codesign` may use the key. `ANYCU_SIGN_ID` chooses another identity.

### End-to-end suites

The end-to-end suites (`scripts/check.sh <name>`) drive real apps on a Mac with Accessibility and Screen Recording granted. GitHub
runs most of them on its own Macs every night. For a risky change the maintainer gives your pull request
the label `real-apps`: they then run on it too, at once and after each push while the label is there. To try one yourself, run only
those your change touches, and say in your pull request which you ran:

| Your change | Suites | They need |
|---|---|---|
| Engine: reading, clicking, typing | `engine finder windows keyroute faults` | nothing more |
| Browsers | `chrome coexist-chrome tabs unseen` | Google Chrome |
| The Chrome extension | `extension` | Chrome for Testing (`npx @puppeteer/browsers install chrome@stable` downloads it), as `parity/Google Chrome for Testing.app` in `$ANYCU_DEV_SCRATCH` |
| Preview, tasks | `session` | nothing more |
| Electron apps | `electron` | npm, for `scripts/electron-fixture.sh` |
| Microsoft Excel | `office` | Excel, licensed and not running |

Before you start one:

- Leave the Mac alone while it runs. Suites that bring windows up wait until nobody has touched it for three minutes.
- Build nothing at the same time. A build slows the apps down, and checks then fail for no reason.
- The first time a new build takes a picture, macOS may ask whether AnyCU may bypass its window picker. Answer it before you go on.
- **Don't run `install`, `update` or the ignored unit test on a Mac you are working on.** They replace the files of programs that
  just ran. On macOS 27.3 that can crash a system service and throw you to the login window.

### What happens to your pull request

Two checks have to pass before a merge:

- `mac`: the formatting, the written rules, clippy and the unit tests, and then the app builds
  ([check.yml](.github/workflows/check.yml)).
- `lint`: the shell scripts, the workflows, the dependencies and the website's links ([lint.yml](.github/workflows/lint.yml),
  [deny.toml](deny.toml)).

`mac` needs one of GitHub's Macs, which are few, so it does everything in one job and runs only when your change touches
something it reads. For a change of words it shows as skipped, and that counts as passed. A job that waits a quarter of an hour for a Mac is
given up by GitHub and shows as cancelled: [retry-mac.yml](.github/workflows/retry-mac.yml) starts it again, up to three times, so
a red mark of that kind needs nothing from you.

If you changed code, GitHub also fuzzes the settings reader (the other targets need a Mac and run every night), and breaks the safety rules you changed to see that a test notices. With
the label `real-apps` it lets the app work in real apps on its own Macs ([real-apps.yml](.github/workflows/real-apps.yml)).
[docs/testing.md](docs/testing.md) says what each of these is for. For a pull request from outside, the
maintainer starts these checks by hand. They have no access to the signing key or to any other secret. Changes to what
decides safety or what people install ([CODEOWNERS](.github/CODEOWNERS)) take longer to review than others.

## What every change needs

1. The quick checks pass.
2. A test that fails without the change, if it alters behaviour or fixes a bug. This is a must.
3. The matching section of [docs/behaviour.md](docs/behaviour.md) updated. Read it before you change that
   code: its rules are binding.
4. A line under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md), if a person who uses AnyCU would notice the
   change. It opens with two or three words in bold and ends with the pull request
   ([how an entry is written](docs/releasing.md#the-page-of-a-release)). It needs no version: [the release chooses the number](docs/releasing.md#which-number).
5. One change in one pull request. It is merged by squash, so its title becomes the commit: say what changes, in
   plain words.

## Rules that matter most

The full list is in [AGENTS.md](AGENTS.md). These are the ones a new contributor is most likely to meet:

- **No policy in engine crates.** `anycu-sys`, `-ax`, `-input`, `-capture` and `-engine` hold no rules about
  what is allowed. Those live in `anycu-policy` and `anycu-runtime`.
- **Raw FFI only in `anycu-sys`.** CI fails on an `extern "C"` block anywhere else.
- **Sensitive checks fail closed.** If AnyCU can't tell what an action would do, it asks or refuses.
- **Input goes to one process.** Never post to the global event stream, never move the real cursor.
- **Never read or type into a password field.**
- **A result says what really happened.** Never report success that wasn't seen.

## An app that doesn't work

Use the
[app compatibility form](https://github.com/anycu/any-computer-use/issues/new?template=app-compatibility.yml).
It asks for:

- the app and its version;
- what the agent was asked to do;
- what AnyCU returned;
- whether the same step works by hand.

Remove private text and screenshots first.

## Writing with AI

Contributions written with AI are welcome, if you have run the code and understand it. You answer for it in
review. [AGENTS.md](AGENTS.md) is written for coding agents working on this repository; point yours at it.

## Licence

By contributing you agree that your work is licensed under the [MIT licence](LICENSE).
