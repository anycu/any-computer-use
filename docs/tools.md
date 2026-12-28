# The tools

What an agent gets from AnyCU: one MCP server with 16 tools, the same for every agent.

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
