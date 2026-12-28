# Limits

What AnyCU can't do today, or does only in part. The limits of its safety rules are in
[SECURITY.md](../SECURITY.md#known-limits).

- **Macs:** Apple silicon and macOS 26 or later only.
- **Not a sandbox.** AnyCU's rules cover what an agent does through AnyCU. An agent with its own shell still has it.
- **Not every terminal inside an app is recognised.** AnyCU asks before an agent types into the terminal of VS Code,
  Cursor, Windsurf and most websites. In Xcode, Zed and JetBrains apps it depends on what the app says about its fields,
  and commands run by a button or a menu don't ask. To rule it out, set the app to Blocked or See only in Settings → Apps.
- **Risky buttons, most sign-ins and browser warnings are recognised by their English names.** A translated or icon-only
  button may not ask.
- **A password field is known by its markup.** A page that builds one as plain text can get past that.
- **Canvases** (drawing areas, timelines, video) show few elements, so agents work there from the picture.
- **A window you can't see.** While you are in a full-screen app or on another desktop, agents still read and use a window
  of Chrome, another Chromium browser or an Electron app, but there is no picture of it: canvases can't be used there, a
  page can't be scrolled, and nothing is done inside a frame of a page. A minimized window, and the windows of an app you
  hid, can be read and have their fields filled, but take no click, key or scroll. Each page an agent opens in Chrome while
  you are in a full-screen app shows you your desktop for a second or two. Every case, your own full-screen Chrome among
  them: [docs/behaviour.md](behaviour.md#browsers).
- **Finder files can't be dragged in the background.** Agents copy and move them with menu commands.
- **Finder is read whole in list view only.** In icon and gallery view Finder shows an agent just the items on screen. A
  search in an icon or gallery view still counts and names the folder's other files, and tells the agent how to reach
  one (scroll, or switch its window to list view); in column view an agent works with what is on screen.
- **Pop-up windows** that a page opens can come to the front for a moment. AnyCU then gives the front back. Chrome
  also stays in front for about half a second when an agent's action there fails halfway, and after an agent
  opens a window from your own full-screen Chrome the result can say your window stayed when it left for a moment.
- **Secrets are hidden by pattern.** Likely one-time codes, keys and card numbers are taken out of the text agents read.
  This can miss some, and a screenshot shows what the window shows.
- **Not notarized by Apple.** Releases are signed with AnyCU's own certificate.
