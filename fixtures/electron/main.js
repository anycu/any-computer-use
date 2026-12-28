// AnyCU test fixture: the repo's web test page in a background Electron window.
// FIXTURE_SAVE=1 also opens a native Save sheet on it (like Chrome's "Save As"); the
// chosen path is written to FIXTURE_SAVE_OUT.
const { app, BrowserWindow, dialog } = require('electron');
app.whenReady().then(() => {
  const w = new BrowserWindow({ x: 20, y: 500, width: 720, height: 520, show: false, title: 'AnyCU Electron Fixture' });
  w.loadFile(process.env.FIXTURE_HTML);
  w.once('ready-to-show', () => {
    w.showInactive(); // never take focus
    if (process.env.FIXTURE_SAVE === '1') {
      dialog.showSaveDialog(w, { defaultPath: 'anycu-fixture.txt' }).then((r) => {
        const out = process.env.FIXTURE_SAVE_OUT;
        if (out) require('fs').writeFileSync(out, r.canceled ? 'canceled' : 'saved:' + r.filePath);
      });
    }
  });
});
app.on('window-all-closed', () => app.quit());
