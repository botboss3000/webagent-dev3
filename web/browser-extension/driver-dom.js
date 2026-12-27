// Firefox's page driver (desktop and Android): Firefox has no debugger API for extensions, so
// the agent's tab is read and acted on by page.js, injected into the extension's isolated
// script world of the agent's own tabs only. The overlay is injected beside it and comes back
// on each new page of an agent tab, since there is no new-document hook.
import {dialogAnswer} from './guard.js';
import {settleLoad} from './settle.js';

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const FILES = ['probe.js', 'page.js', 'overlay.js'];
// Every script runs at once (injectImmediately), also in a page still loading: Firefox otherwise
// holds it until the document is idle, so a read during loading would not answer at all.
// dialogs.js goes only where the core allows changing the page's own world (pageWorld: a site
// the agent may use); off the list the overlay still shows, out of the page's reach.
// A page that loads while the person has control is marked as theirs (overlay and dialogs.js's
// mark) before dialogs.js is added, so their own dialogs stay real on the new page too.
const injectAll = async tabId => {
  await chrome.scripting.executeScript({injectImmediately: true, target: {tabId}, files: FILES});
  if (await isPaused()) {
    await chrome.scripting.executeScript({injectImmediately: true, target: {tabId}, func: () => window.__webagentPage?.overlay('user', [true])});
  }
  if (await pageWorldAllowed(tabId)) {
    await chrome.scripting.executeScript({injectImmediately: true, target: {tabId}, files: ['dialogs.js'], world: 'MAIN'});
  }
};

const attached = new Set();
let mayRun = async () => false, pageWorldAllowed = async () => false, isPaused = async () => true;
const LOADING = 'The agent tab is still loading, or its page shows a dialog the extension cannot close in Firefox; read it again in a moment, and if it still does not answer, ask the person to close any dialog in that tab';
const STUCK = 'The agent tab is not answering, probably because the page shows a dialog the extension cannot close in Firefox; ask the person to close it in that tab, then read the page again';

// Methods that change nothing on the page, so a call that failed may simply run again.
const REPEATABLE = new Set(['readyState', 'loadState', 'scrollY', 'overlay', 'read', 'point', 'frameAt', 'changes']);
// A page that does not answer in this time is stuck, most likely on a dialog the extension
// cannot close in Firefox (one shown before dialogs.js ran, or "leave this page?").
const STUCK_MS = 10000;

// Run `method` of page.js in the tab's top document, injecting page.js and the overlay first
// where the document does not have them yet (a new page). A document that is still being
// replaced may refuse a call that changes nothing: try that again.
async function inPage(tabId, method, ...args) {
  for (let attempt = 1; ; attempt += 1) {
    try {
      let timer;
      const [first] = await Promise.race([
        chrome.scripting.executeScript({injectImmediately: true, target: {tabId},
          func: (name, list) => window.__webagentPage ? {value: window.__webagentPage[name](...list)} : {missing: true},
          args: [method, args]}),
        new Promise((resolve, reject) => {
          timer = setTimeout(async () => {
            const tab = await chrome.tabs.get(tabId).catch(() => null);
            reject(new Error(tab?.status === 'complete' ? STUCK : LOADING));
          }, STUCK_MS);
        }),
      ]).finally(() => clearTimeout(timer));
      const reply = first?.result;
      if (reply?.missing) {
        if (attempt >= 3) throw new Error('The agent tab does not take the extension\'s script; read it again in a moment');
        // Never into a page the overlay may not be on (off the list, this app, a private host): a
        // click or key may just have led there, before the core's next check.
        if (!await mayRun(tabId)) throw new Error('The agent tab is on a page the extension does not run on');
        await injectAll(tabId);
        continue;
      }
      if (first?.error) throw first.error;
      return reply?.value;
    } catch (error) {
      const message = String(error?.message || error);
      if (!REPEATABLE.has(method) || /no longer on the page|not answering|still loading/.test(message) || attempt >= 3) throw new Error(message);
      await sleep(150);
    }
  }
}

// Reads what page.js collected where it already runs; never injects it just to ask (a page
// without it has nothing to report).
async function collect(tabId, method) {
  let timer;
  try {
    const [first] = await Promise.race([
      chrome.scripting.executeScript({injectImmediately: true, target: {tabId},
        func: name => window.__webagentPage ? window.__webagentPage[name]() : null, args: [method]}),
      new Promise(resolve => { timer = setTimeout(() => resolve([]), 2000); }),
    ]);
    return first?.result ?? null;
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
  }
}

// Waits until the tab has loaded (settle.js settleLoad); true once it has.
const waited = new Map();
// The id settle() compares (`from`): the document's time origin.
const documentId = async tabId => (await inPage(tabId, 'loadState').catch(() => null))?.doc;
function settle(tabId, from) {
  return settleLoad({tab: tabId,
    status: async () => (await chrome.tabs.get(tabId)).status,
    state: () => inPage(tabId, 'loadState')}, waited, from);
}

export const driver = {
  name: 'Firefox',
  init({showsOverlay, pageWorld, paused}) {
    mayRun = showsOverlay;
    isPaused = paused;
    pageWorldAllowed = pageWorld;
    chrome.tabs.onRemoved.addListener(tabId => { attached.delete(tabId); waited.delete(tabId); });
    // A new page in an agent tab gets the overlay at once, so the user's take-over is seen
    // before the agent's next action.
    chrome.tabs.onUpdated.addListener(async (tabId, change) => {
      if (change.status !== 'complete' || !attached.has(tabId) || !await showsOverlay(tabId)) return;
      await injectAll(tabId).catch(() => {});
    });
  },
  attached: tabId => attached.has(tabId),
  // How many popup windows the page opened since the last call (Firefox gives them no opener tab).
  takePopups: async tabId => await collect(tabId, 'takePopups') || 0,
  // Firefox's page.js reports in the dialogs' own words; mapped to the Chrome driver's records.
  async takeDialogs(tabId) {
    const taken = await collect(tabId, 'takeDialogs') || [];
    return taken.map(({type, message, url}) => dialogAnswer(type, message, url).record);
  },
  async attach(tabId) { attached.add(tabId); },
  async detach(tabId) { attached.delete(tabId); },
  overlay: (tabId, method, ...args) => inPage(tabId, 'overlay', method, args),
  settle, documentId,
  watch: tabId => inPage(tabId, 'watch'),
  changes: tabId => inPage(tabId, 'changes'),
  async navigate(tabId, url) {
    await chrome.tabs.update(tabId, {url});
    await sleep(300);
  },
  async read(tabId) {
    const {lines, names} = await inPage(tabId, 'read');
    return {lines, names: new Map(names)};
  },
  point: (tabId, ref) => inPage(tabId, 'point', ref),
  frameAt: (tabId, ref) => inPage(tabId, 'frameAt', ref),
  click: (tabId, ref) => inPage(tabId, 'click', ref),
  focus: (tabId, ref) => inPage(tabId, 'focus', ref),
  prepareType: async (tabId, ref, clear) => await inPage(tabId, 'prepareType', ref, clear) === true,
  insertText: (tabId, text) => inPage(tabId, 'insertText', text),
  key: (tabId, name) => inPage(tabId, 'key', name),
  async scroll(tabId, dy) {
    await inPage(tabId, 'scroll', dy);
    await sleep(300);
    return inPage(tabId, 'scrollY');
  },
};
