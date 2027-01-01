// Links that open an agent's Browser page (docs/browser-page.md, "A link to it"). The server makes them and the
// agent gives one to the person; in this window it shows the tab it was given for, elsewhere it opens the address.
import { readAgentPath } from '../../../shell/agent-address.js';

const isWeb = (url) => /^https?:\/\//i.test(url);

/**
 * { agentId, url, chat, tab } for such a link of this app, otherwise null; only a web address counts as `url`.
 * `agentId` is the agent's short name when the link has that.
 */
export function readLink(href, origin = window.location.origin) {
  let link;
  try { link = new URL(href, origin); } catch { return null; }
  const path = readAgentPath(link.pathname);
  const its = (name) => link.searchParams.get(name) || '';
  if (link.origin !== origin || path?.page !== 'browser') return null;
  return { agentId: path.name, url: isWeb(its('page')) ? its('page') : '', chat: its('pageChat'), tab: Number(its('pageTab')) || 0 };
}

// Kept on the window: the shell and the page may each load a copy of this file (one with ?v=).
const KEY = '__agentBrowserLink';
/** Remembers what a link asks for until its Browser page takes it. */
export const want = (link) => { globalThis[KEY] = link; };
/** The link that asked for the page of `agentId`, once; null when there is none. */
export function takeWanted(agentId) {
  const wanted = globalThis[KEY];
  globalThis[KEY] = null;
  return wanted?.agentId === agentId ? { url: wanted.url, chat: wanted.chat, tab: wanted.tab, ...(wanted.element ? { element: wanted.element } : {}) } : null;
}

/** The chat the person has open with each agent, kept the same way. */
const CHATS = '__agentBrowserChats';
export const setChat = (agentId, chat) => { (globalThis[CHATS] ??= new Map()).set(agentId, chat); };
/** Another person uses this page now (a website's chat): nothing of the last one's stays. */
export const forgetLinks = () => { globalThis[KEY] = null; globalThis[CHATS]?.clear(); globalThis[RUNS] = null; };
export const chatOf = (agentId) => globalThis[CHATS]?.get(agentId) || '';

/** The chats on this page and whether a run of theirs is going on: agent → [{ id, live }], kept the same way. */
const RUNS = '__agentBrowserRuns';
export function setRuns(runs) {
  globalThis[RUNS] = runs;
  document.dispatchEvent(new CustomEvent('agent-browser:runs'));
}
export const runsOf = (agentId) => globalThis[RUNS]?.get(agentId) ?? [];
