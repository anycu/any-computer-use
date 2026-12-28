# Third-party notices

AnyCU's background-input engine reuses techniques, and in places ports logic, from the open-source projects below. Both are MIT licensed, and we thank their authors.

## Cua Driver: github.com/trycua/cua
Ported into `crates/anycu-input/src/skylight.rs`:
- The SkyLight background click recipe:
  - posting through `SLEventPostToPid`;
  - the stamped event fields (gesture phase, click state, subtype, target pid, window number, click group);
  - the window-location stamp, which is window-local on macOS 27+;
  - the `mouseMoved` primer and the off-screen (-1, -1) primer click for Chromium's user-activation gate.
- Keyboard authentication messages through `SLSEventAuthenticationMessage`.
- Looking up a window's process through `SLSGetWindowOwner` / `SLSGetConnectionPSN`.

```
MIT License

Copyright (c) 2025 Cua AI, Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## yabai: github.com/koekeishiya/yabai
The focus-without-raise pattern: a 248-byte event record posted with `SLPSPostEventRecordTo`, which makes a window key without raising it or activating its app.

```
The MIT License (MIT)

Copyright (c) 2019 Åsmund Vikane

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Rust libraries
These libraries are compiled into the app and its MCP bridge. Each is offered under the MIT license (some also under other licenses), and AnyCU uses them under MIT. Exact versions are in `Cargo.lock`. The Rust standard library, by the Rust project's contributors, is compiled in under the same license.

| Libraries | Copyright notice |
|---|---|
| [aho-corasick](https://github.com/BurntSushi/aho-corasick), [memchr](https://github.com/BurntSushi/memchr) | Copyright (c) 2015 Andrew Gallant |
| [base64](https://github.com/marshallpierce/rust-base64) | Copyright (c) 2015 Alice Maz |
| [bitflags](https://github.com/bitflags/bitflags), [regex, regex-automata, regex-syntax](https://github.com/rust-lang/regex) | Copyright (c) 2014 The Rust Project Developers |
| [libc](https://github.com/rust-lang/libc) | Copyright (c) The Rust Project Developers |
| [hashbrown](https://github.com/rust-lang/hashbrown) | Copyright (c) 2016 Amanieu d'Antras |
| [equivalent](https://github.com/indexmap-rs/equivalent) | Copyright (c) 2016--2023 |
| [indexmap](https://github.com/indexmap-rs/indexmap) | Copyright (c) 2016--2017 |
| [serde, serde_core](https://github.com/serde-rs/serde), [serde_json](https://github.com/serde-rs/json) | by Erick Tryzelaar and David Tolnay (no notice in the license file) |
| [itoa](https://github.com/dtolnay/itoa), [zmij](https://github.com/dtolnay/zmij) | by David Tolnay (no notice in the license file) |
| [objc2, block2, objc2-encode, objc2-foundation, objc2-app-kit, objc2-core-foundation, objc2-core-graphics, objc2-screen-capture-kit](https://github.com/madsmtm/objc2) | Copyright 2026 Mads Marquart |

```
MIT License

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Icons of other products on the website
`site/assets/agents/` holds the icons of the agents AnyCU connects, each taken from its maker's own website or app on
2026-12-28 and shown unchanged beside its name, to say which products AnyCU works with. They are their makers'
trademarks and are not covered by AnyCU's MIT licence. None of these makers made or endorses AnyCU. A maker who wants
its icon removed can say so in an issue, and it is removed.
