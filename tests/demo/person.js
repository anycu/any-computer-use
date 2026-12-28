#!/usr/bin/env osascript -l JavaScript
// The person of the recording (record.py): moves the real pointer, presses real mouse buttons and real keys.
//   person.js type <text> | move <x> <y> <seconds> | click
// It would take over the Mac of whoever runs it, so it works on GitHub's throwaway Macs only.
ObjC.import("CoreGraphics")
ObjC.import("Foundation")
const KEYS = { a: 0, s: 1, d: 2, f: 3, h: 4, g: 5, z: 6, x: 7, c: 8, v: 9, b: 11, q: 12, w: 13, e: 14, r: 15, y: 16, t: 17,
  1: 18, 2: 19, 3: 20, 4: 21, 6: 22, 5: 23, 9: 25, 7: 26, 8: 28, 0: 29, o: 31, u: 32, i: 34, p: 35, l: 37, j: 38, "'": 39, k: 40,
  ",": 43, n: 45, m: 46, ".": 47, " ": 49, "\n": 36 }
const post = e => $.CGEventPost($.kCGHIDEventTap, e)
const wait = delay

function press(char) {
  const lower = char.toLowerCase(), shift = char !== lower
  for (const down of [true, false]) {
    const e = $.CGEventCreateKeyboardEvent($(), KEYS[lower], down)
    $.CGEventSetFlags(e, shift ? $.kCGEventFlagMaskShift : 0)
    post(e)
    wait(0.01)
  }
}

function pointer(kind, at) { post($.CGEventCreateMouseEvent($(), kind, $.CGPointMake(at.x, at.y), 0)) }

function run([what, a, b, c]) {
  const mac = Application.currentApplication()
  mac.includeStandardAdditions = true
  if ($.NSProcessInfo.processInfo.environment.objectForKey("GITHUB_ACTIONS").js !== "true" || !mac.doShellScript("/usr/sbin/sysctl -n hw.model").startsWith("VirtualMac"))
    throw new Error("Only on one of GitHub's throwaway Macs.")
  const here = $.CGEventGetLocation($.CGEventCreate($()))
  if (what === "type") {
    for (const char of a) {
      press(char)
      wait(0.02 + Math.random() * 0.04 + (".,".includes(char) ? 0.2 : 0))
    }
  } else if (what === "move") {
    const steps = Math.round(Number(c) * 60), to = { x: Number(a), y: Number(b) }
    for (let i = 1; i <= steps; i++) {
      const t = i / steps, k = t * t * (3 - 2 * t)
      pointer($.kCGEventMouseMoved, { x: here.x + (to.x - here.x) * k, y: here.y + (to.y - here.y) * k - 40 * Math.sin(Math.PI * k) })
      wait(1 / 60)
    }
  } else if (what === "click") {
    pointer($.kCGEventLeftMouseDown, here)
    wait(0.08)
    pointer($.kCGEventLeftMouseUp, here)
  }
}
