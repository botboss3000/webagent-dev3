// A draft check in the person's own browser (0.19.0): the agent looks at its own unreleased page in
// this app, at the app's own address (docs/browser-extension-draft.md). The one time an agent's tab may
// be on the app. Such a tab is opened for the check only and keeps its request rules for as long as it
// is open: everything it asks of the app goes with the check's own view-only sign-in instead of the
// person's, and nothing but reading goes out: no other method, no live connection (a WebSocket would
// carry the person's sign-in, and Chrome changes nothing on it without the wss permission). So the person's sign-in never leaves that tab, also
// after the check ended, and what the page would save or send is stopped here as well as on the server.
// Free of Chrome APIs except `api`, so node --test can check it.
import {hostOf} from './guard.js';

// What an agent may do there: look. `close` is for tidying up.
export const DRAFT_ACTIONS = new Set(['open', 'navigate', 'read', 'scroll', 'screenshot', 'wait_for', 'close']);
export const LOOK_ONLY = 'A draft check in the person\'s own browser only looks: read, scroll, screenshot and navigate. To press or type there, check the draft in the server browser or the browser inside the app';
// A check nobody uses any more ends, and its tab is closed.
export const DRAFT_IDLE_MS = 5 * 60 * 1000;

const KINDS = ['main_frame', 'sub_frame', 'stylesheet', 'script', 'image', 'font', 'object', 'xmlhttprequest', 'ping', 'media', 'websocket', 'other'];

// The check a call came with, or null: only for the app this browser is linked to.
export function draftOf(call, origin) {
  const {cookie, host, ends} = call?.draft_check || {};
  if (typeof cookie !== 'string' || !/^[\w.~-]{16,512}$/.test(cookie) || !(ends > 0)) return null;
  return host && host === hostOf(origin) ? {cookie, host, ends: ends * 1000} : null;
}

// Whether `url` is a page of the app the check is about.
export function inDraft(url, draft) {
  try { return !!draft && new URL(url).protocol === 'https:' && hostOf(url) === draft.host; } catch { return false; }
}

// The rules of an agent's call while it acts in the draft's tab: this app and nothing else.
export function draftRules(rules) {
  return {...rules, sites: [rules.draft.host], blocked: [], consent: null};
}

// The request rules of tab `tab`, numbered from its slot.
export function requestRules(tab, slot, {cookie, host}) {
  const where = {tabIds: [tab], urlFilter: `||${host}^`, resourceTypes: KINDS};
  return [
    {id: slot * 3 + 1, priority: 1, condition: where, action: {type: 'modifyHeaders',
      requestHeaders: [{header: 'cookie', operation: 'set', value: 'v3_session=' + cookie}, {header: 'authorization', operation: 'remove'}],
      responseHeaders: [{header: 'set-cookie', operation: 'remove'}]}},
    {id: slot * 3 + 2, priority: 2, condition: {...where, excludedRequestMethods: ['get', 'head']}, action: {type: 'block'}},
    {id: slot * 3 + 3, priority: 2, condition: {...where, resourceTypes: ['websocket']}, action: {type: 'block'}},
  ];
}

// The tabs of draft checks: tab -> {slot, cookie, ends, used}, in session storage, so they outlast the
// background. One change at a time, and the request rules always before the record says they are there.
export function draftTabs(session, api) {
  let queue = Promise.resolve();
  const all = async () => await session.get('draftTabs') || {};
  const turn = work => {
    const next = queue.then(work);
    queue = next.catch(() => {});
    return next;
  };
  return {
    all,
    has: async tab => tab in await all(),
    put: (tab, draft, now = Date.now()) => turn(async () => {
      const tabs = await all(), old = tabs[tab];
      const used = Object.values(tabs).map(entry => entry.slot);
      let slot = old?.slot ?? 0;
      while (!old && used.includes(slot)) slot += 1;
      if (old?.cookie !== draft.cookie) {
        const addRules = requestRules(tab, slot, draft);
        await api.updateSessionRules({removeRuleIds: addRules.map(rule => rule.id), addRules});
      }
      await session.set('draftTabs', {...tabs, [tab]: {slot, cookie: draft.cookie, ends: draft.ends, used: now}});
    }),
    // For a tab that is gone: with the tab open, its rules stay.
    drop: tab => turn(async () => {
      const tabs = await all(), old = tabs[tab];
      if (!old) return;
      await api.updateSessionRules({removeRuleIds: [1, 2, 3].map(part => old.slot * 3 + part)});
      delete tabs[tab];
      await session.set('draftTabs', tabs);
    }),
    over: async (now = Date.now()) => Object.entries(await all())
      .filter(([, {ends, used}]) => now > ends || now - used > DRAFT_IDLE_MS).map(([tab]) => Number(tab)),
  };
}
