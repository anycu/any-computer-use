# How AnyCU is tested

AnyCU acts in other people's apps. So its tests do too: they start real apps, connect the way an agent does, and then look at
the app and at the disk to see what happened. What AnyCU says about itself counts for nothing there.

## What runs, and when

| | What it answers | When |
| --- | --- | --- |
| **Unit tests** | Do the rules decide right? Who has to be asked, what is hidden, what a secret looks like, what a signature must be. About 400 tests in Rust | every pull request that touches what they read |
| **Lints** | Formatting, warnings as errors, and the rules a search can hold: no code posts input to the whole Mac or moves the pointer. Shell scripts, workflows and dependencies: known holes, licences, sources | every pull request, and once a week; the part about the code only when a pull request touches it |
| **Real apps** | Does an agent get the right thing done in TextEdit, Calculator, Finder, Chrome, Electron and Excel, and does nothing else happen? More than 600 checks in 16 suites | most of them on [GitHub's Macs](../.github/workflows/real-apps.yml), on macOS 26 and 27, every night, and on a pull request that has the label `real-apps`; all of them on a Mac of our own before a release |
| **Fuzzing** | Can odd input break what reads it? [Six targets](../fuzz/README.md): what an agent sends, web addresses, settings files, Markdown, secrets | ten minutes each every night; a pull request that touches them fuzzes the settings reader for a minute (the others need a Mac) |
| **Mutation testing** | Would the tests notice? A tool breaks the safety rules in many small ways, one at a time, and a test has to fail each time | the changed lines of a pull request, all of `anycu-policy` once a week |
| **Installer and updates** | A damaged download, another signature, no room, no network: does the old version stay? Then a real update from one version to the next | when the installer or the updater changes |
| **Real models** | Do Claude and Codex finish small jobs, and do they ever say "done" when it isn't? | by hand, before larger releases |
| **Numbers** | Time, size and memory, by one command | [numbers.md](numbers.md) |

One test is a film. [`tests/demo/record.py`](../tests/demo/record.py) lets two agents work in Chrome and Finder while a third
script types in TextEdit with real key presses, as a person would. It records the screen and fails unless every typed word is
in the note, TextEdit stayed in front, the files are in their folders and nothing was paid. It has caught two mistakes no other
test saw. After an action that failed, AnyCU left Chrome in front, and the rest of the typed text went into the web page. And
macOS gives the keyboard to an open menu, even in an app in the background: five letters typed while an agent chose from a page's
pop-up never reached the note. Both are fixed.

## Each promise, and the checks behind it

Search the repository for a name to read its check. Names in `code` are unit tests, names in "quotes" are checks in real apps.

| AnyCU says | Checked by |
| --- | --- |
| It never moves your pointer | "the user's own pointer did not move for it"; `scripts/check.sh rules` fails on code that could |
| Your app stays in front | "front app never changed"; "an action that fails halfway leaves the user's app in front, at most a blink aside"; "Finder never came to the front"; `the_front_goes_back_unless_the_user_moved_it` |
| Your keys stay yours | "keys typed for a background Calculator arrive there (391) and not in the holder"; "uncertain key route: the key is withheld, and the call says so and how to hand the app back"; "while the user types, a <select> option is chosen without opening its menu"; "an open menu closes as soon as the user types"; "every word the person typed is in their note" |
| It asks before paying, in every mode | `paying_asks_in_every_mode`, `return_that_pays_asks_in_every_mode`, `a_yes_to_files_is_none_to_paying`; "Return in a field of a checkout form asks as paying, naming the button"; on a scrolled page, "…and one on a button that pays asks as paying, naming it" |
| Sign-ins are yours | `sign_ins_are_handed_to_the_user_in_every_mode`; "the password is the user's to type" |
| It never types into a password field or reads one | `secure_fields_never_typed`, `a_field_that_cannot_be_read_is_refused_like_a_password_field`, `a_password_field_made_visible_stays_one` |
| Password fields are covered in pictures | `a_picture_goes_out_only_with_the_places_of_its_password_fields`; "the picture has the password field covered, and nothing else"; "a password field inside a frame is covered, and nothing else" |
| It does nothing while the Mac is locked | `nothing_runs_while_the_mac_is_locked` |
| Blocked apps don't exist for an agent | `blocked_apps_are_hidden`, `blocked_text_matches_not_found` |
| Blocked websites are refused, also inside another page | `a_blocked_site_is_refused_in_every_mode`, `a_frame_of_a_blocked_site_is_withheld`; "a page that moved to a blocked site while a question about paying waited gets no input" |
| It never clicks through a browser's warning | `a_browser_warning_is_never_clicked_through` |
| It asks before an agent types into a terminal | `what_goes_into_a_terminal_asks_in_every_mode` |
| Your clipboard stays yours | `clipboard_stays_with_the_user`; "the user's clipboard was put back after the paste" |
| Pause and Stop work at once | "Stop ends a call in flight within a second"; "after Stop is acknowledged, no call of that agent sends input (old or new connection)" |
| A new program asks once, and nobody can borrow its name | `a_new_program_asks_once`, `a_program_never_uses_the_answer_given_to_another`, `agent_apps_are_hidden_from_their_own_maker` |
| An answer from an agent's chat counts for what every mode asks only in Autonomous or by opt-in, and never for a sign-in | `chat_answers_what_every_mode_asks_only_in_autonomous_or_by_opt_in_and_never_a_sign_in`, `what_every_mode_asks_goes_to_the_chat_only_by_opt_in_and_a_sign_in_never`, `the_chat_is_asked_about_files_on_this_mac_only_where_it_answers_every_question`; "a question about paying is asked on the Mac only"; "for an agent the user opted in, a question about paying goes to its chat too, and its yes lets the click go ahead"; "…and a sign-in is still asked on the Mac only" |
| A card number typed in two calls is caught, whoever answered before | `an_answer_from_the_chat_never_clears_what_was_sent` |
| An answer from the chat counts once, from its own session, and only with the switch on | `an_answer_from_the_chat_counts_once_and_only_from_its_own_session`, `answers_in_chat_are_turned_on_only_with_confirmation`, `a_new_name_gives_a_program_no_answers_in_chat_back`, `a_question_goes_to_the_chat_and_its_answer_back`; "a question goes to the agent's chat too, and its yes lets the click go ahead". Not tested: how a real agent's app shows the question. The tests stand in for it |
| Nobody loosens a rule behind your back | `loosening_needs_confirmation_in_the_core`, `signed_runtime_detects_edits_made_while_closed`, `mis_signed_settings_are_ignored` |
| It says what really changed | "cmd+option+v moves them into the agent's other folder, checked on disk"; "expect_after that doesn't show: an error that says the input was sent, status unverified"; "closing its own window with expect_gone doesn't say that nothing was done"; "find counts every match in a long list, not only the ones it lists"; "…and a search by role alone counts the list's rows that aren't on screen too"; "an icon view's files that aren't on screen are counted and named from the folder"; "a gallery view names the folder's files too, or says that what it doesn't show was not searched"; "a word of the folder's name doesn't match the files in it" |
| A browser window works while you are in a full-screen app | "a read shows the page as it is now: its ticker goes on, as the page itself counts"; "typing is confirmed, and the page has the text"; "the page noticed nothing of being read: no event, not scrolled, no click or key of the user's"; "a scroll is refused with the reason, and the page stays where it is"; "what is scrolled out of view is brought into view and clicked: the page got the click on it"; "nothing is done in a frame, and the refusal says why"; `an_element_is_in_a_frame_when_a_second_page_is_around_it`; `a_strip_on_the_pages_edge_is_scrolled_away` |
| You are brought back to your full-screen app when a browser comes forward | "…and the person is back in their full-screen window, and the result says what happened"; "in every other call the app in front stayed in front"; `the_users_window_is_asked_for_three_times_at_most`; `where_the_user_is_is_said_only_once_it_is_known` |
| You stay in your own full-screen browser window while an agent works in another window of that browser | "the person in their own full-screen Chrome window: a key for the agent's window is refused, and they stay in theirs"; "…text still goes into a field of the agent's window, and they stay in theirs"; "…a button of the agent's page is pressed through Accessibility: the page got it, and they stay in theirs"; "…and after a window opened from there they are in their full-screen window, and the result says what happened"; "…and a link of that window is followed through Accessibility, and they stay in theirs" |
| A minimized window or a hidden app is read, and what it can't take is refused | "minimized: a read is current, with no picture, and says that nothing can be clicked there"; "…a click and a key are refused with the reason, and the page got nothing"; "…and set_value still works: the page has the text"; "…and back on the screen it has a picture and takes a click again" (the same four for "its app hidden") |
| A click on a scrolled page goes to what is under it | "on a scrolled page a click by element_index reaches its button"; "…a click by x,y is judged as the button under it, and asks nothing"; "…and a click inside a frame of another site, scrolled itself, reaches its button"; "…and a click on the page's button as far below that frame as the page is scrolled goes to the button, not into the frame"; "…and a drag whose end has to be scrolled into view, which moves its start away, is refused" |
| An update comes from AnyCU or not at all | "a release signed by somebody else: refused, with the reason" |

## Run them yourself

```bash
source scripts/dev-env.sh
scripts/check.sh --quick                  # formatting, rules, lints, unit tests: about a minute. Shows nothing on the screen
scripts/build-app.sh                      # a test build in dist/
scripts/check.sh engine finder windows    # real apps. They open windows, so leave the Mac alone meanwhile
```

The top of `scripts/check.sh` names all suites and says what each needs. Read a stranger's change before you run it: a build
runs their code.

The suites that use Finder (`finder`, `coexist-finder`) switch their own test window between Finder's views. Finder takes
the view chosen last, in any window, as its default for folders without a view of their own, so each of these suites
chooses the view it started from again before it ends, and checks it ("Finder's default view for new folders is what it
was"). They need that default to be icon, list or gallery view: a column view names no folder, and the tests' folder limit
refuses a window without one.

### A SLOW line

Some checks have a limit that is only about speed: "Finder get_app_state (no screenshot) under 300 ms". GitHub's Macs are
shared, and now and then one takes longer for the same work. There, and only there, a speed limit missed by little is a line of
its own:

```
SLOW Finder get_app_state (no screenshot) under 300 ms  — 400.12 ms against 300 ms
```

It counts as passed, `scripts/check.sh` counts it in its table ("3 slow"), and the run's page on GitHub shows it as a warning.
"By little" is less than three times the limit, and less than that where three times would let something broken pass: twice for
how long another app may be in front of yours, 1.5 times or less for the agent's cursor keeping up with its window and for the
end of a wait on a web page. Past that the check fails. So does one where anything but the time is wrong: the app in front has to
be yours again, the text has to be in its field. Waits for something that has to happen, such as Finder's copy to another drive
or the preview coming up, last up to three times as long there and give no such line.

`tests/ci/mac.sh`, which runs on GitHub's Macs only, turns this on (`ANYCU_SLOW_MAC=1`). On any other Mac, and in a release
run (`scripts/check.sh --release`), every limit is exact.

## What a change needs

- New behaviour **must** come with a test that fails without it. So must the fix of a bug: first the test that shows the bug,
  then the fix.
- A change to what AnyCU asks, hides or refuses needs a unit test of the rule, and a check in a real app when the change can be
  seen there.
- A test never depends on what is installed on the Mac, nor on how long something happens to take.

## What isn't tested

- **macOS 26, in part.** Every suite passes on macOS 27, on a Mac of our own. The ten suites that run on GitHub's Macs
  pass there on macOS 26 and 27; the others (Excel, the Chrome extension, the installer, the update, working next to a
  person) have run on macOS 27 only.
- **Three checks are set to what AnyCU does today, not to what it should do.** All three are open issues.
  A multi-line text box on a web page takes typed text by keys, because AnyCU can't yet tell a rich editor from a plain text
  area: the check that such text is refused while you type is skipped, and a run with a skip is reported as incomplete, never
  as passed. The check that Chrome gives the front back allows 0.6 s where 0.1 s is the aim. The check that your full-screen
  Chrome window stays allows it to leave for a moment.
- **Other languages.** The apps in the tests are in English, and so are the names of the buttons AnyCU knows.
- **Safari and Firefox** were tried by hand only; the suites use Chrome.
- **Windows on a desktop that isn't showing** are tested in Chrome only. Safari and native apps were not measured there. In
  Chrome, frames inside a page are not refreshed there; AnyCU refuses to act in them until the window shows. A minimized
  window and a hidden app are tested in Chrome too; that a native app drops a click there was measured once, by hand.
- **The Chrome extension behind a full-screen app** was measured once, by hand. No suite has a full-screen window there.
- **Your own full-screen browser window** is tested with Chrome, without the extension. With the extension, and with you
  in a normal window on another desktop than the agent's, it was not measured.
- **A page you zoomed by pinching** was not measured.
- **Finder's column view**, for the reason above: what a search says there was measured by hand. So was a gallery view
  beyond its one check, and no suite has a long grid or a long list of another app that stops a search early.
- **Most agents.** Three of the 17 were tried with a real sign-in ([the table](agents.md)). For the others the tests check the
  settings that are written.
- **How the app looks.** The Preview, the cursor and the cards are checked for what they do. How they look is judged by eye,
  from pictures the app draws of itself.
- **What a model will try.** A test can show what AnyCU asks and refuses, not what an agent comes up with.

## Against which yardstick

- [OpenSSF Best Practices](https://www.bestpractices.dev), level "passing", and the [OSPS Baseline](https://baseline.openssf.org),
  level 1, are what the project aims at. Neither has been applied for yet.
- From 0.2.0 on, a release carries GitHub's attestation of the commit and the workflow that built it ([SLSA](https://slsa.dev), Build level 2).
  Anyone can check it: `gh attestation verify AnyCU.dmg --repo anycu/any-computer-use`.
- Two things a project of one person can't have, and AnyCU doesn't claim: a second person who reads every change, and a review
  from outside.
