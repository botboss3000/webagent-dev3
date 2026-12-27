// Firefox's page driver (desktop and Android): Firefox has no debugger API for extensions, so
// the agent's tab is read and acted on by page.js, injected into the extension's isolated
// script world of the agent's own tabs only. The overlay is injected beside it and comes back
// on each new page of an agent tab, since there is no new-document hook.
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const FILES = ['probe.js', 'page.js', 'overlay.js'];

const attached = new Set();

// Methods that change nothing on the page, so a call that failed may simply run again.
const REPEATABLE = new Set(['readyState', 'scrollY', 'overlay', 'read', 'point', 'frameAt', 'changes']);

// Run `method` of page.js in the tab's top document, injecting page.js and the overlay first
// where the document does not have them yet (a new page). A document that is still being
// replaced may refuse a call that changes nothing: try that again.
async function inPage(tabId, method, ...args) {
  for (let attempt = 1; ; attempt += 1) {
    try {
      const [first] = await chrome.scripting.executeScript({target: {tabId},
        func: (name, list) => window.__webagentPage ? {value: window.__webagentPage[name](...list)} : {missing: true},
        args: [method, args]});
      const reply = first?.result;
      if (reply?.missing) {
        if (attempt >= 3) throw new Error('The agent tab does not take the extension\'s script; read it again in a moment');
        await chrome.scripting.executeScript({target: {tabId}, files: FILES});
        continue;
      }
      if (first?.error) throw first.error;
      return reply?.value;
    } catch (error) {
      const message = String(error?.message || error);
      if (!REPEATABLE.has(method) || /no longer on the page/.test(message) || attempt >= 3) throw new Error(message);
      await sleep(150);
    }
  }
}

async function settle(tabId) {
  for (let i = 0; i < 60; i += 1) {
    const tab = await chrome.tabs.get(tabId).catch(() => null);
    if (tab?.status === 'complete' && await inPage(tabId, 'readyState').catch(() => '') === 'complete') return;
    await sleep(250);
  }
}

export const driver = {
  name: 'Firefox',
  init({showsOverlay}) {
    chrome.tabs.onRemoved.addListener(tabId => attached.delete(tabId));
    // A new page in an agent tab gets the overlay at once, so the user's take-over is seen
    // before the agent's next action.
    chrome.tabs.onUpdated.addListener(async (tabId, change) => {
      if (change.status !== 'complete' || !attached.has(tabId) || !await showsOverlay(tabId)) return;
      await chrome.scripting.executeScript({target: {tabId}, files: FILES}).catch(() => {});
    });
  },
  attached: tabId => attached.has(tabId),
  async attach(tabId) { attached.add(tabId); },
  async detach(tabId) { attached.delete(tabId); },
  overlay: (tabId, method, ...args) => inPage(tabId, 'overlay', method, args),
  settle,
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
