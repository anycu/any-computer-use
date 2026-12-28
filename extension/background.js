// AnyCU's link into Chrome. The AnyCU app asks (through its native messaging
// host, `anycu-mcp`), and Chrome's own tab APIs answer. Pages are read and used only through `cdp`,
// on the app's request, with Chrome's debugger (Chrome shows its bar while that is on).
// Message from the app: {id, cmd, args}. Answer: {id, ok, result} or {id, ok: false, error}.
const HOST = 'io.github.anycu.chrome';
const GROUP = 'AnyCU';
let port = null;
// Tabs the debugger is attached to (the user can end it from Chrome's bar: then it's gone here too).
const attached = new Set();
chrome.debugger.onDetach.addListener(({ tabId }) => { attached.delete(tabId); dialogs.delete(tabId); frames.delete(tabId); });
// The cross-origin frames of each tab (type iframe): sessionId -> targetId. Their commands go to
// {tabId, sessionId}; Chrome 125+. Only frames directly in the page (shortcut: no frames inside those).
const frames = new Map();
// The file chooser each tab last opened (Page.fileChooserOpened), taken by `chooser`.
const choosers = new Map();
// The JavaScript dialog each tab has open (alert, confirm, prompt, beforeunload): it stalls
// every other command on the tab until answered. `waiters` end the stalled commands at once.
const dialogs = new Map();
const waiters = new Map();
// Downloads a tab started, by guid (Page.downloadWillBegin / downloadProgress merged), taken by `downloads`.
const downloads = new Map();
chrome.debugger.onEvent.addListener(({ tabId, sessionId }, method, params) => {
  if (method === 'Target.attachedToTarget' && params.targetInfo.type === 'iframe') {
    const mine = frames.get(tabId) ?? new Map();
    mine.set(params.sessionId, params.targetInfo.targetId);
    frames.set(tabId, mine);
    // The frame takes input like the page does: it draws and answers while its tab is in the background.
    chrome.debugger.sendCommand({ tabId, sessionId: params.sessionId }, 'Emulation.setFocusEmulationEnabled', { enabled: true }).catch(() => {});
  }
  if (method === 'Target.detachedFromTarget') frames.get(tabId)?.delete(params.sessionId);
  if (sessionId) return;
  if (method === 'Page.fileChooserOpened') choosers.set(tabId, params);
  if (method === 'Page.javascriptDialogOpening') {
    dialogs.set(tabId, params);
    waiters.get(tabId)?.forEach((wake) => wake());
  }
  if (method === 'Page.javascriptDialogClosed') dialogs.delete(tabId);
  if (method === 'Page.downloadWillBegin' || method === 'Page.downloadProgress') {
    const mine = downloads.get(tabId) ?? new Map();
    mine.set(params.guid, { ...mine.get(params.guid), ...params });
    downloads.set(tabId, mine);
  }
});

// Tabs a page opened (pop-ups, target=_blank) from a tab we debug: by opener, taken by `opened`.
const popped = new Map();
// Every tab such a page opened, so a pop-up window's tab is listed with the others.
const adopted = new Set();
// The tab showing in each window and the one before it: a page's new tab opens in front, the user's tab goes back.
const showing = new Map();
chrome.tabs.query({ active: true }).then((ts) => ts.forEach((t) => showing.set(t.windowId, t.id)));
chrome.tabs.onActivated.addListener(({ tabId, windowId }) => showing.set(windowId, tabId));
// A link with target=_blank has no openerTabId (it opens without an opener), so the
// navigation event names its source too; the first of the two to arrive does the work.
async function adopt(tabId, from) {
  if (from === undefined || !attached.has(from) || adopted.has(tabId)) return;
  adopted.add(tabId);
  popped.set(from, [...(popped.get(from) ?? []), tabId]);
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  const before = tab && showing.get(tab.windowId);
  // A pop-up window can't join a group: it is still reported.
  const { groupId } = await chrome.tabs.get(from).catch(() => ({ groupId: -1 }));
  if (groupId >= 0) await chrome.tabs.group({ tabIds: tabId, groupId }).catch(() => {});
  if (tab?.active && before !== undefined && before !== from) await chrome.tabs.update(before, { active: true }).catch(() => {});
}
chrome.tabs.onCreated.addListener((tab) => adopt(tab.id, tab.openerTabId));
chrome.webNavigation.onCreatedNavigationTarget.addListener(({ tabId, sourceTabId }) => adopt(tabId, sourceTabId));

// Debugger on, once per tab: focus emulation so a background tab draws and takes input, page events, frames.
const attaching = new Map();
function attach(tabId) {
  if (attached.has(tabId)) return;
  if (!attaching.has(tabId)) attaching.set(tabId, attachNow(tabId).finally(() => attaching.delete(tabId)));
  return attaching.get(tabId);
}
async function attachNow(tabId) {
  const tab = { tabId };
  if ((await chrome.tabs.get(tabId)).incognito) throw new Error('incognito tab');
  await chrome.debugger.attach(tab, '1.3').catch((e) => {
    if (!String(e?.message).includes('Another debugger')) throw e;
    throw new Error('DevTools is open on this tab; close it first');
  });
  attached.add(tabId);
  await chrome.debugger.sendCommand(tab, 'Emulation.setFocusEmulationEnabled', { enabled: true });
  await chrome.debugger.sendCommand(tab, 'Page.enable', {});
  await chrome.debugger.sendCommand(tab, 'Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: false, flatten: true });
}

// A window of an agent's own starts minimized: nothing appears on the user's screen.
const OWN_WINDOW = { type: 'normal', state: 'minimized', focused: false };
// An agent's group in a window that holds nothing but that group: the window is its own. (Read from Chrome
// each time, so it survives this worker's restarts, and a window the user put a tab in is no longer taken.)
async function ownGroup(title) {
  for (const group of await chrome.tabGroups.query({ title })) {
    const tabs = await chrome.tabs.query({ windowId: group.windowId });
    if (tabs.every((t) => t.groupId === group.id)) return group;
  }
}

const commands = {
  ping: async () => ({ version: chrome.runtime.getManifest().version }),

  // The app was updated, and this extension's files with it: Chrome loads them (after the answer).
  async reload() {
    setTimeout(() => chrome.runtime.reload(), 200);
    return {};
  },

  // A new tab for an agent, in its tab group ("<agent> · AnyCU") of the window the
  // user last used. It is not shown: the user's tab stays in front, the agent works in its
  // own through `cdp`. With `own` the group is in a window of the agent's own instead.
  async open({ url, group: title = GROUP, color = 'purple', own = false }) {
    if (own) {
      const mine = await ownGroup(title);
      const tab = mine
        ? await chrome.tabs.create({ windowId: mine.windowId, url, active: false })
        : (await chrome.windows.create({ url, ...OWN_WINDOW })).tabs[0];
      const groupId = await chrome.tabs.group(
        mine ? { tabIds: tab.id, groupId: mine.id } : { tabIds: tab.id, createProperties: { windowId: tab.windowId } },
      );
      await chrome.tabGroups.update(groupId, { title, color, collapsed: false });
      return { tabId: tab.id, windowId: tab.windowId, own: true };
    }
    let win = await chrome.windows.getLastFocused().catch(() => null);
    const usable = (w) => w && w.type === 'normal' && w.state !== 'minimized' && !w.incognito;
    if (!usable(win)) win = (await chrome.windows.getAll()).find(usable);
    if (!win) throw new Error('no window');
    const tab = await chrome.tabs.create({ windowId: win.id, url, active: false });
    const [group] = await chrome.tabGroups.query({ windowId: win.id, title });
    const groupId = await chrome.tabs.group(
      group ? { tabIds: tab.id, groupId: group.id } : { tabIds: tab.id, createProperties: { windowId: win.id } },
    );
    await chrome.tabGroups.update(groupId, { title, color, collapsed: false });
    return { tabId: tab.id, windowId: win.id };
  },

  // The user clicked the agent's preview: their Chrome shows that tab.
  async show({ tabId }) {
    const tab = await chrome.tabs.update(tabId, { active: true });
    const { state } = await chrome.windows.get(tab.windowId);
    await chrome.windows.update(tab.windowId, state === 'minimized' ? { state: 'normal', focused: true } : { focused: true });
    return {};
  },

  // The tabs of the user's normal windows (never incognito): what the app lists for agents.
  async tabs() {
    const groups = new Map((await chrome.tabGroups.query({})).filter((g) => g.title?.endsWith(GROUP)).map((g) => [g.id, g.title]));
    const focused = await chrome.windows.getLastFocused().catch(() => null);
    const last = focused?.state === 'minimized' ? undefined : focused?.id;
    const pops = (await chrome.tabs.query({ windowType: 'popup' })).filter((t) => adopted.has(t.id));
    return [...(await chrome.tabs.query({ windowType: 'normal' })), ...pops]
      .filter((t) => !t.incognito)
      .map((t) => ({ id: t.id, url: t.url, title: t.title, active: t.active, front: t.active && t.windowId === last, ours: groups.has(t.groupId), group: groups.get(t.groupId) }));
  },

  // One DevTools command in a tab, which need not be the showing one: with focus
  // emulation a tab in the background draws, scrolls and takes input like the one in front.
  async cdp({ tabId, method, params, sessionId }) {
    const tab = { tabId };
    await attach(tabId);
    const target = sessionId ? { tabId, sessionId } : tab;
    if (method === 'Page.handleJavaScriptDialog') return (await chrome.debugger.sendCommand(target, method, params ?? {})) ?? {};
    // With a dialog open (or one opening during this command) the page answers nothing:
    // say so now instead of after the 5 s the app waits.
    if (dialogs.has(tabId)) return { dialogOpen: true };
    // (Several commands can wait on one tab at once: the preview's picture and an agent's click.)
    let wake;
    const opened = new Promise((resolve) => { wake = () => resolve({ dialogOpen: true }); });
    const waiting = waiters.get(tabId) ?? new Set();
    waiters.set(tabId, waiting.add(wake));
    const done = chrome.debugger.sendCommand(target, method, params ?? {});
    done.catch(() => {});
    try {
      return (await Promise.race([done, opened])) ?? {};
    } finally {
      waiting.delete(wake);
    }
  },

  // The tabs the page opened since the last call.
  async opened({ tabId }) {
    const tabIds = popped.get(tabId) ?? [];
    popped.delete(tabId);
    return { tabIds };
  },

  // The cross-origin frames attached to the tab: their session ids, for `cdp`. And every frame in it, however deep.
  async frames({ tabId }) {
    await attach(tabId);
    const all = await chrome.webNavigation.getAllFrames({ tabId });
    return { sessions: [...(frames.get(tabId)?.keys() ?? [])], all: all?.map((f) => ({ id: f.frameId, parent: f.parentFrameId, url: f.url })) };
  },

  // The dialog the tab has open, or {}.
  async dialog({ tabId }) {
    return dialogs.get(tabId) ?? {};
  },

  // The tab's downloads (guid, suggestedFilename, state, receivedBytes, totalBytes). Ones that ended are
  // given once; ones still going are given again until they end.
  async downloads({ tabId }) {
    const mine = downloads.get(tabId) ?? new Map();
    const list = [...mine.values()];
    for (const [guid, d] of mine) if (d.state === 'completed' || d.state === 'canceled') mine.delete(guid);
    return { downloads: list };
  },

  // The file chooser the tab opened since the last call, or {}: the page's own dialog never shows.
  async chooser({ tabId }) {
    const c = choosers.get(tabId) ?? {};
    choosers.delete(tabId);
    return c;
  },

  // Tabs the app opened for an agent are closed (it only asks for ones it opened itself).
  async close({ tabIds }) {
    for (const tabId of tabIds) {
      attached.delete(tabId);
      await chrome.debugger.detach({ tabId }).catch(() => {});
      await chrome.tabs.remove(tabId).catch(() => {});
    }
    return {};
  },

  // The task is over: Chrome's "started debugging" bar goes away. The tabs stay.
  async release({ tabIds }) {
    for (const tabId of tabIds ?? [...attached]) {
      attached.delete(tabId);
      await chrome.debugger.detach({ tabId }).catch(() => {});
    }
    return {};
  },
};

function connect() {
  if (port) return;
  port = chrome.runtime.connectNative(HOST);
  port.onMessage.addListener(async ({ id, cmd, args }) => {
    try {
      if (!Object.hasOwn(commands, cmd)) throw new Error(`unknown command ${cmd}`);
      port?.postMessage({ id, ok: true, result: await commands[cmd](args ?? {}) });
    } catch (e) {
      port?.postMessage({ id, ok: false, error: String(e?.message ?? e) });
    }
  });
  // The app isn't running (or was restarted): the alarm below tries again.
  port.onDisconnect.addListener(() => { void chrome.runtime.lastError; port = null; });
}

// An open port keeps this worker alive; while there is none, try every 30 seconds.
chrome.alarms.create('connect', { periodInMinutes: 0.5 });
chrome.alarms.onAlarm.addListener(connect);
chrome.runtime.onStartup.addListener(connect);
chrome.runtime.onInstalled.addListener(connect);
connect();
