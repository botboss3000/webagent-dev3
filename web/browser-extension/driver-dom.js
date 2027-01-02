// Firefox's page driver (desktop and Android): Firefox has no debugger API for extensions, so
// the agent's tab is read and acted on by page.js, injected into the extension's isolated
// script world of the agent's own tabs only. The overlay is injected beside it and comes back
// on each new page of an agent tab, since there is no new-document hook.
import {dialogAnswer} from './guard.js';
import {settleLoad} from './settle.js';

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const FILES = ['secret.js', 'signin-look.js', 'probe.js', 'describe.js', 'testing.js', 'page.js', 'overlay.js'];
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
// Tabs whose loading page is being offered the overlay (onUpdated below).
const loadingTabs = new Set();
const LOADING_EVERY_MS = 250, LOADING_INJECT_MS = 60000;
let mayRun = async () => false, pageWorldAllowed = async () => false, isPaused = async () => true;
const LOADING = 'The agent tab is still loading, or its page shows a dialog the extension cannot close in Firefox; read it again in a moment, and if it still does not answer, ask the person to close any dialog in that tab';
const STUCK = 'The agent tab is not answering, probably because the page shows a dialog the extension cannot close in Firefox; ask the person to close it in that tab, then read the page again';

// Methods that change nothing on the page, so a call that failed may simply run again.
const REPEATABLE = new Set(['readyState', 'loadState', 'scrollY', 'overlay', 'read', 'point', 'frameAt', 'changes', 'describe', 'recheck', 'test']);
// A page that does not answer in this time is stuck, most likely on a dialog the extension
// cannot close in Firefox (one shown before dialogs.js ran, or "leave this page?").
const STUCK_MS = 10000;
// Page methods that leave no effect (#810): the repeatable reads and the change watch.
const NO_EFFECT = new Set([...REPEATABLE, 'watch']);
let effect = () => {};

// Run `method` of page.js in the tab's top document, injecting page.js and the overlay first
// where the document does not have them yet (a new page). A document that is still being
// replaced may refuse a call that changes nothing: try that again.
async function inPage(tabId, method, ...args) {
  // A method that may change the page marks the call started before it is sent (#810), so a reply
  // lost with the page counts as started.
  if (!NO_EFFECT.has(method)) effect();
  for (let attempt = 1; ; attempt += 1) {
    try {
      let timer;
      const [first] = await Promise.race([
        chrome.scripting.executeScript({injectImmediately: true, target: {tabId},
          // Awaited, so a method may answer later (overlay painted, screenshot).
          func: async (name, list) => window.__webagentPage ? {value: await window.__webagentPage[name](...list)} : {missing: true},
          args: [method, args]}),
        new Promise((resolve, reject) => {
          timer = setTimeout(async () => {
            const tab = await chrome.tabs.get(tabId).catch(() => null);
            reject(new Error(tab?.status === 'complete' ? STUCK : LOADING));
          }, STUCK_MS + (method === 'test' && args[0] === 'mutations' ? 10000 : 0));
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
      if (!REPEATABLE.has(method) || /no longer on the page|not answering|still loading|^(changed|not_armed): /.test(message) || attempt >= 3) throw new Error(message);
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
// Why the tab's page cannot be used, or null. Firefox shows its own page under the address when
// a load fails (about:neterror, "Blocked Page") and also for JSON and PDF (its viewers); no
// extension may script those, although this one may script every address (<all_urls>): that
// refusal on a web address is the sign. Which of them it is cannot be told, so both are named;
// the title (in the browser's language) is given.
async function loadError(tabId) {
  const tab = await chrome.tabs.get(tabId);
  if (!/^https?:/.test(tab.url || '')) return null;
  try {
    await chrome.scripting.executeScript({injectImmediately: true, target: {tabId}, func: () => true});
    return null;
  } catch (error) {
    if (!/missing host permission/i.test(String(error?.message || error))) return null;
    const title = tab.title && tab.title !== tab.url && !tab.url.includes(tab.title) ? ` ("${tab.title}")` : '';
    return `Firefox shows its own page there${title}: an error page because it did not load, or its JSON or PDF viewer, which no extension can read`;
  }
}
function settle(tabId, from) {
  return settleLoad({tab: tabId,
    status: async () => (await chrome.tabs.get(tabId)).status,
    stopped: () => isPaused(),
    failed: async () => !!await loadError(tabId).catch(() => null),
    state: () => inPage(tabId, 'loadState')}, waited, from);
}

// Screenshot (0.12.0): the overlay covers what the agent may not see (overlay.js mask), the
// cover is confirmed, the visible part of the tab is captured, the cover is confirmed again, and
// it is always taken away. Returns {data: base64 PNG} or {refused: why}.
async function shot(tabId, allowed) {
  const cover = (method, ...args) => inPage(tabId, 'overlay', method, args);
  // Only true means the cover holds; anything else, nothing back included, is a refusal.
  const check = async () => {
    const holds = await cover('masked', allowed);
    return holds === true ? null : typeof holds === 'string' ? holds : 'the cover is gone';
  };
  try {
    const put = await cover('mask', allowed);
    if (!put || put.refused) return {refused: put?.refused || 'the cover cannot be drawn on this page'};
    // A tab that is not in front draws no animation frames; the capture draws it anew for the
    // picture, so a short wait is enough there (tested: the boxes are in it).
    if (await cover('hidden') === true) await sleep(120);
    else if (await cover('painted') !== true) return {refused: SHOT_HIDDEN};
    let wrong = await check();
    if (wrong) return {refused: wrong};
    // tabs.captureTab names the tab itself (captureVisibleTab would take the window's shown tab).
    let timer;
    const url = await Promise.race([(globalThis.browser ?? chrome).tabs.captureTab(tabId, {format: 'png'}),
      new Promise(done => { timer = setTimeout(() => done(null), SHOT_WAIT_MS); })]).finally(() => clearTimeout(timer));
    if (!url) return {refused: 'the browser did not take the picture within 10 s'};
    wrong = await check();
    if (wrong) return {refused: wrong};
    return {data: url.slice(url.indexOf(',') + 1), covered: put.boxes, masks: put.rects || []};
  } finally {
    await cover('unmask').catch(() => {});
  }
}
const SHOT_WAIT_MS = 10000;
const SHOT_HIDDEN = 'the window is minimised or hidden, so the page is not drawn; ask the person to show it';

// Per tab: the binding of the input under way (B4), {target, expect, extra}; page.js checks it in
// the same task as each of the input's events.
const bound = new Map();

export const driver = {
  name: 'Firefox',
  init({showsOverlay, pageWorld, paused, markEffect}) {
    if (markEffect) effect = markEffect;
    mayRun = showsOverlay;
    isPaused = paused;
    pageWorldAllowed = pageWorld;
    chrome.tabs.onRemoved.addListener(tabId => { attached.delete(tabId); bound.delete(tabId); waited.delete(tabId); loadingTabs.delete(tabId); });
    // A new page in an agent tab gets the overlay at once, so the user's take-over is seen
    // before the agent's next action. Firefox has no new-document hook: from 'loading' on, the
    // scripts are offered again every LOADING_EVERY_MS until the tab is complete (each document
    // takes them once; the old document, still there at first, already has them). Whether the
    // tab's page may have them is asked again before every offer, since a loading page may be
    // redirected anywhere (this app, a private host); the loop then stops. One loop per tab: it
    // ends by itself when the tab is complete, and a 'loading' during it starts none.
    chrome.tabs.onUpdated.addListener(async (tabId, change) => {
      if (!change.status || !attached.has(tabId)) return;
      if (change.status === 'complete') {
        if (await showsOverlay(tabId)) await injectAll(tabId).catch(() => {});
        return;
      }
      if (change.status !== 'loading' || loadingTabs.has(tabId)) return;
      loadingTabs.add(tabId);
      try {
        for (const start = Date.now(); Date.now() - start < LOADING_INJECT_MS;) {
          if (!attached.has(tabId) || !await showsOverlay(tabId)) break;
          await injectAll(tabId).catch(() => {});
          await sleep(LOADING_EVERY_MS);
          const tab = await chrome.tabs.get(tabId).catch(() => null);
          if (!tab || tab.status === 'complete') break;
        }
      } finally {
        loadingTabs.delete(tabId);
      }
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
  shot,
  settle, loadError, documentId,
  watch: tabId => inPage(tabId, 'watch'),
  changes: tabId => inPage(tabId, 'changes'),
  async navigate(tabId, url) {
    effect();
    await chrome.tabs.update(tabId, {url});
    await sleep(300);
  },
  async read(tabId) {
    const {lines, names} = await inPage(tabId, 'read');
    return {lines, names: new Map(names)};
  },
  point: (tabId, ref) => inPage(tabId, 'point', ref),
  // Firefox's input is page events in the top document: without a ref it never reaches a frame.
  frameAt: (tabId, ref) => ref == null ? null : inPage(tabId, 'frameAt', ref),
  describe: (tabId, target, nonce, extra) => inPage(tabId, 'describe', target, nonce, extra),
  // Checked at once too, so a target that already changed is refused before the input starts.
  async bind(tabId, target, expect, extra) {
    bound.delete(tabId);
    await inPage(tabId, 'recheck', {target, expect, extra});
    bound.set(tabId, {target, expect, extra});
  },
  async unbind(tabId) { bound.delete(tabId); return 'done'; },
  click: (tabId, ref) => inPage(tabId, 'click', ref, bound.get(tabId) ?? null),
  // Page events only (page.js): said so in the result.
  hover: async (tabId, ref) => { await inPage(tabId, 'hover', ref); return {synthetic: true}; },
  // A tap as page events (page.js touch). Firefox has no pinch for extensions: core.js refuses it.
  touch: async (tabId, ref) => ({synthetic: true, handled: (await inPage(tabId, 'touch', ref, bound.get(tabId) ?? null))?.handled === true}),
  pinch: null,
  async wheel(tabId, ref, target, dx, dy) {
    const {cancelled} = await inPage(tabId, 'wheel', ref, dx, dy);
    await sleep(300);
    return {synthetic: true, cancelled};
  },
  focus: (tabId, ref) => inPage(tabId, 'focus', ref),
  prepareType: async (tabId, ref, clear) => await inPage(tabId, 'prepareType', ref, clear) === true,
  insertText: (tabId, text) => inPage(tabId, 'insertText', text, bound.get(tabId) ?? null),
  key: (tabId, name) => inPage(tabId, 'key', name, bound.get(tabId) ?? null),
  scrollY: tabId => inPage(tabId, 'scrollY'),
  // browser_test's read-only tools (testing.js); the page settings are not available in Firefox.
  test: (tabId, name, args) => inPage(tabId, 'test', name, args),
  emulate: null,
  middle: async () => null,
  async scroll(tabId, dy) {
    await inPage(tabId, 'scroll', dy);
    await sleep(300);
    return inPage(tabId, 'scrollY');
  },
};
