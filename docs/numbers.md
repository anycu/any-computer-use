# Numbers

Every figure AnyCU is described with comes from one command:

```bash
scripts/build-app.sh              # once: the dev build that is measured
scripts/numbers.sh                # --md for the table below, --json <file> for the same figures as data
```

It takes about four minutes. Leave the Mac alone meanwhile, plugged in, with Low Power Mode off and no builds running:
everything else the Mac does ends up in the times. It opens its own windows in the background and closes them. An app
of the list that is already running is left alone and skipped (Finder and Chrome aside: Finder gets a window of its own,
Chrome a throwaway copy with its own profile), and the run says so.

## Last complete run

- Mac: MacBook Air, Apple M4, 16 GB
- macOS: 27.3.1 (26C91)
- Date: 2026-12-26 02:44
- Build: 202612260149
- Load before and after: 1.4 and 2.7. Nothing was skipped.

| Figure | Median (p50) | p95 | Details |
| --- | --- | --- | --- |
| Engine read: TextEdit | 9.3 ms | 13.4 ms | 10 elements, 395 characters |
| Engine read: Calculator | 11.2 ms | 32.1 ms | 29 elements, 773 characters |
| Engine read: Finder | 54.8 ms | 68.7 ms | 90 elements, 3011 characters |
| Engine read: Google Chrome | 7.6 ms | 9.5 ms | 37 elements, 1354 characters |
| Engine read: Microsoft Excel | 52.3 ms | 63.9 ms | 102 elements, 4005 characters |
| Engine read: Microsoft Word | 69.7 ms | 80.0 ms | 114 elements, 4497 characters |
| Engine read: Microsoft PowerPoint | 242 ms | 323 ms | 53 elements, 3100 characters |
| Engine read: all apps | 52.3 ms |  | 7 apps; fastest Google Chrome 7.6 ms, slowest Microsoft PowerPoint 242 ms |
| get_app_state, no picture: TextEdit | 25.9 ms | 35.8 ms |  |
| get_app_state, no picture: Calculator | 38.0 ms | 46.4 ms |  |
| get_app_state, no picture: Finder | 66.9 ms | 77.6 ms |  |
| get_app_state, no picture: Google Chrome | 29.3 ms | 37.3 ms |  |
| get_app_state, no picture: Microsoft Excel | 72.4 ms | 95.7 ms |  |
| get_app_state, no picture: Microsoft Word | 78.0 ms | 90.1 ms |  |
| get_app_state, no picture: Microsoft PowerPoint | 120 ms | 325 ms |  |
| get_app_state, no picture: all apps | 66.9 ms |  | 7 apps; fastest TextEdit 25.9 ms, slowest Microsoft PowerPoint 120 ms |
| get_app_state, with picture: TextEdit | 111 ms | 125 ms | picture 1312 × 844, 35 KB |
| get_app_state, with picture: Calculator | 105 ms | 114 ms | picture 460 × 816, 45 KB |
| get_app_state, with picture: Finder | 139 ms | 151 ms | picture 1456 × 734, 97 KB |
| get_app_state, with picture: Google Chrome | 144 ms | 165 ms | picture 1456 × 1059, 74 KB |
| get_app_state, with picture: Microsoft Excel | 116 ms | 136 ms | picture 1456 × 891, 215 KB |
| get_app_state, with picture: Microsoft Word | 114 ms | 128 ms | picture 1456 × 829, 80 KB |
| get_app_state, with picture: Microsoft PowerPoint | 315 ms | 377 ms | picture 1456 × 937, 172 KB |
| get_app_state, with picture: all apps | 116 ms |  | 7 apps; fastest Calculator 105 ms, slowest Microsoft PowerPoint 315 ms |
| Click (Calculator key) | 256 ms | 283 ms | 20 clicks |
| Typing 40 characters (TextEdit) | 108 ms | 172 ms | 10 times; 370 characters a second |
| Start | 112 ms |  | 3 starts: 112 ms, 109 ms, 152 ms |
| Memory after the runs | 75.3 MB |  | resident |
| App (release build) | 13.5 MB |  |  |
| Lines of Rust (crates/) | 52,740 |  |  |
| Lines of Swift (app/Sources) | 10,345 |  |  |
| Rust unit tests (#[test]) | 364 |  |  |
| Rust packages from elsewhere | 32 |  |  |

### What held from run to run, and what did not

Seven minutes earlier the same command, on the same windows, gave an "all apps" engine read of 14.5 ms, not 52.3 ms. The difference is
the three Office apps: Excel 14.5 and then 52.3 ms for the same 102 elements, Word 16.7 and 69.7 ms, PowerPoint 41.7 and 242 ms. They
answered three to six times more slowly in one run than in the other, and why is not known yet. TextEdit (7.3 and 9.3 ms),
Chrome (8.0 and 7.6), Calculator (12.8 and 11.2) and Finder (50.9 and 54.8) stayed where they were.

So, until that is understood, AnyCU is described only with what held in every run of that night:

- **The engine reads a small window in 8 ms** (TextEdit's note of 10 elements and the small page in Chrome of 37: 7 to 9 ms in four runs).
  Larger windows and slower apps took 11 to 70 ms, PowerPoint's start window up to 242 ms.
- **A whole look at a window, with its picture, takes about 0.11 s** (110 and 116 ms over all seven apps), and 26 to 78 ms without the
  picture in six of the seven apps.
- **The app is 14 MB** (13,989,966 bytes, the release build of the code that is released; 13,456,462 bytes that night).
- **While it waits, the app uses 0.3 % of one processor core**: 0.25 % in each of two runs of the `session` suite that night
  (the whole app with its menu bar item, no task open, over 20 seconds; `ps` counts in steps of 0.05 % there). With a task
  open and the small preview it was 2 to 4 %, with the live preview 3 to 4 %.
- Not the "all apps" engine figure, not the memory figure (54, 55, 180 and 75 MB in four runs, 148 MB in the one below).

## The run on the code that is released

The same command once more in the evening, on the code of version 0.1.0. It is not a complete run, so the one above stays the
reference for what it left out.

- Mac and macOS as above
- Date: 2026-12-26 19:15
- Build: 202612261912 (the release has later corrections, to the search of long lists and Finder's
  views and to two result texts, which none of the timed figures goes through; they were not measured again)
- Load before and after: 2.0 and 2.5, so the Mac was busier than at night
- Four of the seven apps. TextEdit and Calculator were open on this Mac for something else, so the command left them alone
  and skipped the click and the typing with them. Word's window did not come up in 30 s.

| Figure | Median (p50) | p95 | Details |
| --- | --- | --- | --- |
| Engine read: Finder | 45.1 ms | 53.0 ms | 98 elements, 4215 characters |
| Engine read: Google Chrome | 8.1 ms | 9.4 ms | 37 elements, 1354 characters |
| Engine read: Microsoft Excel | 26.6 ms | 43.9 ms | 54 elements, 2090 characters |
| Engine read: Microsoft PowerPoint | 174 ms | 408 ms | 54 elements, 3378 characters |
| get_app_state, no picture: Finder | 75.4 ms | 81.7 ms |  |
| get_app_state, no picture: Google Chrome | 31.0 ms | 44.3 ms |  |
| get_app_state, no picture: Microsoft Excel | 51.2 ms | 64.5 ms |  |
| get_app_state, no picture: Microsoft PowerPoint | 156 ms | 356 ms |  |
| get_app_state, with picture: Finder | 146 ms | 163 ms | picture 1456 × 734, 173 KB |
| get_app_state, with picture: Google Chrome | 144 ms | 159 ms | picture 1456 × 1059, 74 KB |
| get_app_state, with picture: Microsoft Excel | 116 ms | 134 ms | picture 1456 × 891, 207 KB |
| get_app_state, with picture: Microsoft PowerPoint | 390 ms | 462 ms | picture 1456 × 937, 182 KB |
| Start | 140 ms |  | 3 starts: 140 ms, 140 ms, 178 ms |
| Memory after the runs | 147.9 MB |  | resident |
| App (release build of 0.1.0) | 14.0 MB |  | 13,989,966 bytes; built from the released code at 20:30 |
| Download (AnyCU.dmg) | 5.4 MB |  | 5,367,316 bytes |
| Download (AnyCU.zip) | 4.9 MB |  | 4,908,171 bytes |
| Lines of Rust (crates/) | 55,553 |  | counted on the released code |
| Lines of Swift (app/Sources) | 10,347 |  |  |
| Rust unit tests (#[test]) | 405 |  | counted on the released code |
| Rust packages from elsewhere | 32 |  |  |

No "all apps" rows here: with four apps they would not be the figure of the seven above.

What it says about the figures AnyCU is described with:

- **8 ms for a small window** held: the small page in Chrome took 8.1 ms (7.6 and 8.0 at night). TextEdit's note was not measured.
- **About 0.11 s for a whole look with its picture** was not measured as such: it is the median of seven apps, and the three
  quickest of them (TextEdit, Calculator, Word) are missing here. Of the apps measured in both runs, Chrome (144 ms) and
  Excel (116 ms) took exactly what they took at night, Finder 146 ms against 139, PowerPoint 390 against 315.
- **The app grew from 13.5 to 14.0 MB** with the code written since: the texts now say 14 MB.
- **Start** took 140 ms against 112 at night. Five more starts by themselves, eight minutes later at a load of 2.4, took 126 to
  166 ms. Whether that is the busier Mac or the newer code was not looked into; this figure is quoted nowhere.
- Excel's window had 54 elements here and 102 at night, so its engine read can't be compared.

## What each figure is

**p50** is the median: half of the runs were faster. **p95** is the time that 95 of 100 runs stay under; with 30 runs that
is the second slowest, with 20 clicks too, with 10 typings the slowest.

**"All apps"** is the median of the apps' medians, with the fastest and the slowest app beside it. Every app that was
measured counts. It is only as steady as the apps' own answers: see "What held from run to run" above before you quote
one. The figure of a single app is said only with its name and its number of elements.

| Figure | What it is and how it is measured | What it leaves out |
| --- | --- | --- |
| Engine read | The engine reads one window through macOS Accessibility and writes it as text: buttons, fields, rows. 30 reads in a row, inside one process (`scripts/anycu.sh cli bench`) | The rules, the redaction, the picture, and the way to the agent and back: **an agent never gets an answer this fast.** The first read of an app is slower than the ones that follow |
| get_app_state, no picture | The whole call as an agent makes it: through the bridge to the app, the read, the rules, the text back. 30 calls, each for the full window (`full=true`). Without that, a second call would only answer "No change" | The time the model takes to think, which is usually far longer. The first read of an app, made once before and not counted |
| get_app_state, with picture | The same with a picture of the window, which is what an agent gets when it asks for nothing else. 30 calls, in turn with the ones above, each after a pause of 0.8 s: without the pause AnyCU reuses its list of windows and the picture looks up to four times cheaper than it is for an agent | As above. The picture's size is that of the last call |
| Click | One click on a Calculator key by its element number, 20 times: checking the key is still the same, pressing it, waiting to see what changed, and reporting it. Most of it is that wait | Clicks by position (x, y), and apps that answer more slowly than Calculator |
| Typing | 40 characters into a TextEdit note, 10 times, with the check that they arrived. Characters a second is 40 divided by the median | The text goes in as one piece, not key by key, so a longer text has a higher figure. Apps that only take keys are slower |
| Start | From the command that starts AnyCU without its interface until agents can connect, 3 times; the median and all three | The menu bar, the Preview and the other windows of the full app. The file was read before, so a first start after a restart of the Mac is slower |
| Memory | Resident memory of that process after all the runs (`ps`), one reading. It varies a lot: three trial runs on 2026-12-26 gave 54, 55 and 180 MB, for a reason not looked into. One run's figure says little | The interface, which adds its own; the small bridge each agent starts |
| App | The bytes of all files in the app, in MB of 1,000,000 bytes, as Finder counts. The release build when `dist/release` has one, else the dev build that was measured, which also holds the test commands; the row says which | |
| Download | The zip and the dmg in `dist/release`, when they are there | |
| Code | Lines in the Rust files under `crates/` and the Swift files under `app/Sources`, with blank lines, comments and tests; the number of `#[test]` functions; the packages in `Cargo.lock` that come from elsewhere, those that other packages bring included | |

## The windows that are read

| App | Window |
| --- | --- |
| TextEdit | a note of one line; about 10 elements, so its time says little about other apps |
| Calculator | its window |
| Finder | a folder of 20 files, in the view this Mac uses for new folders |
| Google Chrome | a small local test page (`fixtures/web/index.html`), far smaller than most websites |
| Microsoft Excel | a sheet of six rows |
| Microsoft Word | a document of one line |
| Microsoft PowerPoint | the window it starts with (recognised by its English title). It lists recent files, so its size differs from Mac to Mac; the script prints counts and times only, never what a window says |

These are small windows. A long web page or a large project takes longer.

## Described elsewhere, not measured by this command

- **Tasks done right.** Real models do scratch tasks and the result is checked on disk or in the app:
  `python3 tests/parity/run.py --arms anycu --runs 3`, then
  `python3 tests/parity/scoreboard.py --print --since <date, like 20261226>`. Without `--print` or `--out` the second one
  writes `tests/parity/results/scoreboard.md`.
- **CPU while idle.** The `session` suite (`scripts/check.sh session`) measures the full app for 20 seconds with no task
  open and fails at 0.5 % or more.
