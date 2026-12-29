# Fuzzing

`cargo fuzz` (libFuzzer) makes up inputs, keeps those that reach new code, and stops at the first one that breaks what
a target promises. This folder is a workspace of its own: nothing in it goes into the app. The targets reach private
functions through one `fuzzing` module per crate, compiled only for them (`cfg(fuzzing)`).

| Target | Reads | Promises |
| --- | --- | --- |
| `site` | an address (`runtime/src/tools/web.rs`) | The host AnyCU judges is the one a browser goes to (the `url` crate); no spelling of a blocked website's address may be used |
| `redact` | text around a made-up secret (`policy/src/redact.rs`, `anycu_ax::cut`) | The secret never comes out, whole or as the half a cut left; one typed into a page is found |
| `agent_config` | another program's settings file: JSON, JSON with comments, Codex's TOML (`runtime/src/agents.rs`) | With AnyCU's entry it still parses and says all it said; taken out, it says what it did before; a file that can't be read is refused. Other parsers judge that |
| `settings` | a settings file to import (`policy/src/transfer.rs`) | What comes out is in range and reads back the same; every rule it loosens is named |
| `markdown` | text to paste (`engine/src/markdown.rs`) | Only its own tags, each closed in order; a long text takes no longer than its length and doesn't blow up |
| `messages` | what an agent writes to the bridge, and a line on the socket (`mcp`, `protocol`) | One answer for each request, under its id; no field of another type or out of range is taken for something else |

`settings` builds everywhere, the others on a Mac only. No target reads a real file, connects to AnyCU or starts a program.

## Run one
```bash
source scripts/dev-env.sh
rustup toolchain install nightly-2026-12-20 --profile minimal
cargo install cargo-fuzz --locked --version 0.13.2
mkdir -p fuzz/corpus/site
cargo +nightly-2026-12-20 fuzz run site fuzz/corpus/site fuzz/seeds/site -- -max_total_time=60 -timeout=10
```
What it finds worth keeping goes into `fuzz/corpus/` (not in Git); `fuzz/seeds/` has a few examples to start from.

## Replay a crash
The input is in `fuzz/artifacts/<target>/`, or in the artifact of the failed run on GitHub:
```bash
cargo +nightly-2026-12-20 fuzz run site fuzz/artifacts/site/crash-…
cargo +nightly-2026-12-20 fuzz tmin site fuzz/artifacts/site/crash-…   # the shortest input that still breaks it
```
Fix the cause, with a unit test beside the code that fails before the fix. A crash may be a promise that is too strong:
then correct the target and say why there.

On GitHub (`.github/workflows/fuzz.yml`) each target runs for ten minutes every night, one machine at a time. A pull request that touches the code fuzzes `settings` for a minute: the other targets need a Mac.
The nightly compiler and cargo-fuzz are pinned there and above: change them together.
