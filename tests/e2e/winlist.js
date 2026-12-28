// JXA (no permissions needed): the on-screen windows front to back (OptionAll is not in z-order), as JSON.
//   osascript -l JavaScript tests/e2e/winlist.js                 one snapshot (front to back, all layers)
//   osascript -l JavaScript tests/e2e/winlist.js sample <secs> <ms>   a snapshot every <ms> for <secs>, one line each
ObjC.import('CoreGraphics');
ObjC.import('Foundation');
function snap() {
  const l = ObjC.deepUnwrap(ObjC.castRefToObject(
    $.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly | $.kCGWindowListExcludeDesktopElements, 0)));
  return l.map((w) => ({
    id: w.kCGWindowNumber, pid: w.kCGWindowOwnerPID, owner: w.kCGWindowOwnerName, name: w.kCGWindowName || '',
    layer: w.kCGWindowLayer, on: !!w.kCGWindowIsOnscreen, b: [w.kCGWindowBounds.X, w.kCGWindowBounds.Y, w.kCGWindowBounds.Width, w.kCGWindowBounds.Height],
  }));
}
function run(argv) {
  if (argv[0] !== 'sample') return JSON.stringify(snap());
  const end = Date.now() + Number(argv[1]) * 1000, out = [];
  while (Date.now() < end) {
    out.push(JSON.stringify({ t: Date.now() / 1000, w: snap().filter((w) => w.on || w.owner === 'AnyCU') }));
    $.NSThread.sleepForTimeInterval(Number(argv[2]) / 1000);
  }
  return out.join('\n');
}
