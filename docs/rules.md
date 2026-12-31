# What AnyCU asks, and what it never does

AnyCU has two kinds of rules. Some are fixed in its code and hold whatever is on the screen. Others depend on what it can
recognise in a window: a button's name, a field's markup, what a Finder command would do. The lists below say which is which,
and [Limits](limits.md) says where recognition ends.

**AnyCU asks before an agent does one of these, where it recognises it:**

- sends or posts something, including Return in messaging apps and in multi-line text boxes on web pages, and the send shortcut of a mail app (in the text of a mail Return only starts a new line; anywhere else in a mail app it asks)
- pays, buys, subscribes or donates
- deletes something for good (moving it to the Trash doesn't ask)
- shares something, or presses a button such as Confirm, Merge or Deploy
- copies or moves files to another drive
- gives files to a website (not in Autonomous), or opens a file on your Mac in a browser
- types a card number, IBAN, US Social Security number or API key into a web page
- types into a terminal it recognises inside another app or a web page
- pastes what you copied
- clicks a spot AnyCU can't identify

It also hands you every sign-in it recognises, and asks once before a program it has not seen may use AnyCU ("Let
\<agent\> use AnyCU?"). It doesn't ask which app or website an agent may use. A card without an answer for 5 minutes
counts as no.

**Answers in chat** (Settings → Agents, on for every agent). An agent's app may also show AnyCU's question in its chat, and
the first answer counts, there or on the card. What every mode asks stays on your Mac: paying, card numbers and keys,
terminals, your clipboard, files for a website and files opened in a browser. Two things let the chat answer those too:
Autonomous, and the second switch of an agent, which is off. Sign-ins and a new program are never answered in
chat. A yes there counts once, never as "Always allow", and it is that app's word that you answered.

**AnyCU never does these, whatever the mode and whatever you allowed:**

- move your pointer, or send input to the whole Mac instead of one app
- work while the Mac is locked
- let an agent use or see Blocked apps: terminals, automation tools, System Settings, Keychain, password managers,
  several agent apps and AnyCU itself
- type into a field it knows as a password field, or give an agent what is in one
- open a website on your Blocked websites list, read it or send it input
- connect an agent by itself: you tick each one

**And it holds these back as far as it can recognise them:**

- A password field is covered in every picture an agent gets. Where AnyCU can't tell where the field is, it sends no
  picture. [Four narrow cases](../SECURITY.md#known-limits) are known in which a cover can be missing.
- A blocked website shown in a frame inside another page is left out of what an agent reads and covered in pictures.
- The button that goes on past a browser's "unsafe site" warning is refused, by its English name.

**Modes.** Four of them. Balanced, the default, asks as listed above. Ask every step also asks before every click and keystroke.
Autonomous, and an app you set to Full access, ask only what every mode asks: paying, sign-ins, card numbers and keys,
typing into a terminal, your clipboard and files opened in a browser. In Autonomous, files an agent gives to a website
go without a question, except a file AnyCU can't name, a hidden file or one in a hidden folder or a Library folder, and
a key or password store. The first four have switches in
Settings → Approvals; [settings.md](settings.md) explains every setting.
Unattended asks nothing at all: not before paying, a terminal or any file, and no sign-in is handed to you. It is for
work nobody is there to answer, it is off unless you choose it, and Settings asks before turning it on. "Every mode" on
this page means every mode but that one.
