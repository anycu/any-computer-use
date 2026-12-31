# Settings

Every setting of AnyCU, as it is in the settings file. Most have a row in the Settings window; the last column names it.

## Change a setting without the window

1. Settings → Advanced → **Export Settings…** writes all of them to a file you can read. The agents AnyCU knows are left
   out unless you tick "Include the agents AnyCU knows": they belong to the programs on your Mac.
2. Edit the file. You can delete what you don't want to change: a key the file doesn't have keeps its value. Keep
   `version`.
3. Settings → Advanced → **Import Settings…** shows what the file changes, what that loosens and which keys it doesn't
   know. Nothing is applied before you click Import. With "Confirm with Touch ID to loosen a rule" on, a looser file asks for
   Touch ID or your password.

This file changes two settings and nothing else:

```json
{
  "version": 10,
  "approvals": { "autonomy": "ask_every_step" },
  "privacy": { "keep_days": 1 }
}
```

Files from version 8 and older, where some keys had other names, are still read and brought up to date. A file from a newer
version is refused.

Editing AnyCU's own `settings.json` doesn't work. AnyCU signs it, so that an agent or a script can't loosen a rule by
writing to it: a change from outside is put back within seconds, or ignored when AnyCU starts.

## After an update, and going back to an older version

When an update changes the layout of the settings, AnyCU brings yours up to date and keeps the file from before next to the
new one, as `settings.v9.json` for version 9. An older AnyCU doesn't read settings from a newer one: it keeps the file, as
`settings.v10.json` for version 10, starts with its default settings and says so in Activity. A file AnyCU can't read is kept as
`settings.unreadable.json` in the same way. The files are in `~/Library/Application Support/AnyCU/v2`, and AnyCU never reads
them by itself. To get your values back, choose the file in Settings → Advanced → **Import Settings…**, in an AnyCU at least
as new as the file: it shows what changes before anything does.

## The settings

**Loosens** says whether a change can give agents more freedom, and which one does.

## `general`

| Key | Default | What it does | Loosens | In the window |
| --- | --- | --- | --- | --- |
| `general.launch_at_login` | `true` | Opens AnyCU when you log in. | No | General → Open at login |
| `general.show_menu_bar_icon` | `true` | Shows the icon in the menu bar. | No | General → Show in the menu bar |
| `general.show_in_dock` | `true` | Shows AnyCU in the Dock and in ⌘-Tab. | No | General → Show in the Dock |
| `general.dock_cursor` | `true` | The agent's cursor leaves the Dock icon when an agent starts and returns when it is done. Only while AnyCU is in the Dock. | No | General → The agent's cursor rests in the Dock icon |
| `general.dock_cursor_keeps_color` | `false` | The cursor in the Dock icon keeps the colour of the agent that used it last. Off: it is white. | No | No row: set it in a file and import it |
| `general.stop_all_shortcut` | `"ctrl+option+cmd+."` | The shortcut that stops every agent. Empty: none. | No | General → Stop all |
| `general.pause_all_shortcut` | `"ctrl+option+cmd+p"` | The shortcut that pauses or resumes every agent. Empty: none. | No | General → Pause or resume all |
| `general.appshot_shortcut` | `""` | The shortcut for an Appshot: a picture and the text of the window in front, kept in memory for your agents to read. Empty: Appshots are off. With a shortcut, for example `"ctrl+option+cmd+a"`, the menu bar also has "Take Appshot". | No | No row: set it in a file and import it |
| `general.check_for_updates` | `true` | Asks GitHub for the number of the newest version at launch and once a day. Installing one is always your click. | No | General → Check for updates every day |
| `general.keep_awake_while_working` | `true` | Keeps the display on while a task is open. | No | General → Keep the Mac awake while an agent works |

## `agents`

| Key | Default | What it does | Loosens | In the window |
| --- | --- | --- | --- | --- |
| `agents.new_agents` | `"ask"` | What happens when a program AnyCU hasn't seen makes its first call: `"ask"`, `"allow"` or `"refuse"`. | A step from `"refuse"` to `"ask"` to `"allow"` | Agents → A new program |
| `agents.rules` | `{}` | The agents AnyCU knows: whether each is on (`enabled`), the most it may do (`max_tier`), whether its chat may answer AnyCU's questions (`answers_in_chat`, on), also those asked in every mode (`answers_all_in_chat`, off; Autonomous allows it without this; never a sign-in), and the program it is tied to (`identity`, `program`). Left out of an export unless you include it; a file that has it replaces the whole list. | A new agent, more access, either kind of answers in chat, another `identity`, or taking out an agent that was limited or had answers in chat off | Agents → Agents AnyCU knows |
| `agents.colors` | `{}` | The colour each agent keeps, by its place in AnyCU's list of colours. Left out of an export unless you include the agents. | No | No row: AnyCU sets it |
| `agents.idle_end_seconds` | `10` | Ends a task after this many seconds without a call, for agents that don't say when their turn ends. | No | Advanced → End a task after a pause of |
| `agents.hooked_idle_end_seconds` | `120` | The same for agents that do say so, in case they don't. | No | No row: set it in a file and import it |
| `agents.close_blank_windows` | `true` | At the end of a task, closes windows the agent opened that show nothing. | No | Advanced → Close empty windows the agent opened |
| `agents.same_window` | `"wait"` | What happens when an agent wants a window another agent is using: `"wait"`, `"refuse"` or `"share"`. | `"share"` | Agents → Two agents, one window |
| `agents.same_window_wait_seconds` | `120` | How long the second agent waits: 5 to 3600 seconds. Only with `"wait"`. | No | Agents → Longest wait |
| `agents.user_window` | `"wait"` | What agents do in the window you are using: `"wait"` acts while you pause, `"refuse"` keeps them out of it. | From `"refuse"` to `"wait"` | Agents → The window you're using |

## `apps`

An access level is one of `"blocked"`, `"ask"` (asks the first time, then as `"type"`), `"see"`, `"click"`, `"type"` and `"full"`.
Apps are named by their bundle id, such as `"com.apple.Notes"`.

| Key | Default | What it does | Loosens | In the window |
| --- | --- | --- | --- | --- |
| `apps.default_tier` | `"type"` | What agents may do in an app without a rule of its own. | A higher level | Apps → Access for other apps |
| `apps.rules` | `{}` | The access level of single apps: `{"com.apple.Notes": "see"}`. A file replaces the whole list. | A higher level for an app | Apps → Apps with their own rule |
| `apps.blocked` | `[]` | Apps agents never see, besides the ones that are always hidden. A file replaces the whole list. | Taking an app out | Apps → Blocked apps |

## `approvals`

| Key | Default | What it does | Loosens | In the window |
| --- | --- | --- | --- | --- |
| `approvals.autonomy` | `"balanced"` | How much agents do on their own: `"ask_every_step"`, `"balanced"`, `"autonomous"` or `"unattended"`. With `"autonomous"`, an agent's chat may also answer what every mode asks, except sign-ins. `"unattended"` asks nothing, whatever the switches below say: not before paying, a terminal, sensitive text, the clipboard or a file, and no sign-in is handed over. | A mode that asks less | Approvals → How much agents do on their own |
| `approvals.ask_for_risky_buttons` | `true` | Balanced asks before clicks on buttons such as Send, Post, Delete and Share. | Turning it off | Approvals → Risky buttons |
| `approvals.ask_for_send_keys` | `true` | Balanced asks before Return, or a line break in typed text, in messaging apps and in larger text boxes on web pages, and before the send shortcut of a mail app (in the text of a mail Return only starts a new line; anywhere else in a mail app it asks). | Turning it off | Approvals → Return in messaging and mail apps |
| `approvals.ask_for_unknown_targets` | `true` | Balanced asks before a click when AnyCU can't tell what it will hit. A click on the sheet or slide itself in Excel and PowerPoint doesn't ask, because it only selects, unless the file is of a type that can hold macros (`policy::is_document_page`). | Turning it off | Approvals → Clicks on unlabeled spots |
| `approvals.ask_for_file_transfers` | `true` | Balanced asks before files are moved or copied to another drive. | Turning it off | Approvals → Files going to another drive |
| `approvals.ask_for_sensitive_text` | `true` | Asks in every mode before card numbers, IBANs, Social Security numbers and API keys are typed into a web page. | Turning it off | Approvals → Card numbers and keys typed into a web page |
| `approvals.ask_for_terminals` | `true` | Asks in every mode before an agent types into a terminal AnyCU recognises inside an editor or a web page: a terminal runs what is typed as a command. | Turning it off | Approvals → Typing into a terminal |
| `approvals.ask_for_payments` | `true` | Asks in every mode before buttons and links that pay or order. | Turning it off | Approvals → Paying |
| `approvals.hand_off_sign_ins` | `true` | Hands sign-ins to you in every mode; the agent waits. Agents never type or read passwords, on or off. | Turning it off | Approvals → Sign-ins are handed to me |
| `approvals.extra_risky_words` | `[]` | More words that make a button risky. A file replaces the whole list. | Taking a word out | Approvals → More risky words |
| `approvals.extra_messaging_apps` | `[]` | More apps (bundle ids) where Return may send. A file replaces the whole list. | Taking an app out | Approvals → More messaging apps |
| `approvals.timeout_seconds` | `300` | How long a request waits for you before it is declined: 15 to 3600 seconds. | No | Approvals → Decline after |
| `approvals.sound` | `true` | Plays a sound when an agent needs your answer. | No | Approvals → Play a sound |
| `approvals.require_auth_to_loosen` | `false` | Asks for Touch ID or your password before any change that loosens a rule. | Turning it off | Approvals → Confirm with Touch ID to loosen a rule |

## `browsers`

| Key | Default | What it does | Loosens | In the window |
| --- | --- | --- | --- | --- |
| `browsers.tabs_in` | `"my_window"` | In Chrome with AnyCU's extension, where an agent's pages open. `"my_window"`: a tab group in the window you use. `"own_window"`: a minimized window of the agent's own. Without the extension, and in other browsers, an agent always gets a window of its own. | No | Browsers → With the Chrome extension, an agent's pages open in |
| `browsers.pages_in_tabs` | `true` | Another page an agent opens is a new tab of its window, not a new window. | No | No row: set it in a file and import it |
| `browsers.ask_new_sites` | `false` | Asks the first time an agent uses a website. Not asked in Autonomous. | Turning it off | Browsers → Ask before a new website |
| `browsers.allowed_sites` | `[]` | Websites agents use without that question. `"example.com"` covers its subdomains. A file replaces the whole list. | Adding one | Browsers → Allowed websites |
| `browsers.blocked_sites` | `[]` | Websites agents can't open or use, in any mode. `"example.com"` covers its subdomains. A file replaces the whole list. | Taking one out | Browsers → Blocked websites |
| `browsers.close_tabs_at_end` | `false` | Closes an agent's tab group when its turn ends or you stop it. | No | Browsers → Close an agent's tab group when it's done |
| `browsers.close_own_window_at_end` | `true` | Closes the window an agent opened without the extension when its turn ends or you stop it. It stays if you used it, it is in front, it has a tab the agent didn't open, or a page asks before closing. | No | Browsers → Close an agent's own browser window when it's done |
| `browsers.keep_windows_drawing` | `true` | Keeps an agent's own browser window at the screen's edge, so the browser goes on drawing its pages behind your windows. | No | No row: set it in a file and import it |

## `preview`

| Key | Default | What it does | Loosens | In the window |
| --- | --- | --- | --- | --- |
| `preview.show` | `"always"` | When the live preview shows: `"always"` (while agents work), `"approvals"` (only when an approval needs you) or `"never"` (approvals come as a card of their own). | No | Preview → Show the preview |
| `preview.style` | `"window"` | How a task's preview first appears: `"window"` (live) or `"pill"` (a tab at the screen's edge). | No | No row: set it in a file and import it |
| `preview.corner` | `"top_right"` | Where the preview first appears: `"top_right"`, `"top_left"`, `"bottom_right"` or `"bottom_left"`. | No | No row: set it in a file and import it |
| `preview.width` | `320` | The preview's width: 200 to 900 points. | No | Preview → Size |
| `preview.fps` | `30` | Pictures per second while the preview shows: 1 to 60. | No | No row: set it in a file and import it |
| `preview.minimized_hidden` | `false` | A minimized preview is gone until you choose Show Preview. Off: it is a tab at the screen's edge. | No | Preview → When minimized |
| `preview.cursor_on_windows` | `true` | Draws each agent's cursor on the window it works in. | No | Preview → Agent cursor on windows |
| `preview.cursor_glow` | `true` | A soft glow around each agent's cursor. | No | Preview → Cursor glow |
| `preview.cursor_glow_breathes` | `true` | The glow slowly breathes. Off: it is still. | No | Preview → Glow breathes |
| `preview.cursor_glow_color` | `""` | The glow's colour as `"#RRGGBB"`. Empty: the agent's colour. | No | Preview → Glow colour |
| `preview.cursor_idle` | `"float"` | What an agent's cursor does while the agent waits: `"float"`, `"rock"` or `"still"`. | No | Preview → While an agent waits |
| `preview.hide_when_watching` | `true` | Hides the preview while you are in the agent's window. | No | Preview → Hide the preview while I'm in the agent's window |
| `preview.hide_in_full_screen` | `true` | Hides the preview while an app is full screen. An approval still shows. | No | Preview → Hide the preview while an app is full screen |

## `privacy`

| Key | Default | What it does | Loosens | In the window |
| --- | --- | --- | --- | --- |
| `privacy.keep_days` | `7` | How many days Activity is kept: 1 to 365. | No | Privacy → Keep activity for |
| `privacy.keep_screenshots` | `true` | Keeps the pictures agents saw with Activity. | No | Privacy → Keep screenshots |
| `privacy.max_screenshot_mb` | `200` | The most space those pictures take, in MB; the oldest go first. 0: no limit. | No | Privacy → Space for screenshots |
| `privacy.redact_secrets` | `true` | Replaces likely one-time codes, API keys, tokens, card numbers and private keys before an agent reads them. | Turning it off | Privacy → Hide secrets from agents |

## `advanced`

| Key | Default | What it does | Loosens | In the window |
| --- | --- | --- | --- | --- |
| `advanced.screenshots_for_agents` | `true` | Sends agents a picture of the window with each look. Off: never, only the accessibility tree. | No | Advanced → Pictures for agents |
| `advanced.screenshot_max_edge` | `1456` | The longer side of those pictures: 512 to 3000 pixels. | No | No row: set it in a file and import it |
| `advanced.screenshot_quality` | `75` | Their JPEG quality: 10 to 100. | No | No row: set it in a file and import it |
| `advanced.max_tree_nodes` | `1500` | The most elements of a window an agent reads at once: 100 to 10000. | No | No row: set it in a file and import it |
| `advanced.efficient_mode` | `false` | Fewer tokens: a picture only when the agent asks for one, and at most 600 elements of a window. | No | Advanced → Pictures for agents |

`version` is the version of the settings file, now 10. AnyCU sets it.
