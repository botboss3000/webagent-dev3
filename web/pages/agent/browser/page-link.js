// Links that open an agent's Browser page (docs/browser-page.md, "A link to it"). The agent gives one
// to the person; in this window it shows the tab it was given for, elsewhere it opens the address.

const isWeb = (url) => /^https?:\/\//i.test(url);

/** The link to the Browser page of `agentId`, showing `url` when there is one, in `tab` of `chat` where it is open. */
export function linkTo(agentId, url = '', { chat = '', tab = 0 } = {}, origin = window.location.origin) {
  const link = new URL('/app', origin);
  for (const [name, value] of [['tab', 'agents'], ['agent', agentId], ['agentView', 'browser']]) link.searchParams.set(name, value);
  if (isWeb(url)) {
    if (chat && tab) { link.searchParams.set('pageChat', chat); link.searchParams.set('pageTab', tab); }
    link.searchParams.set('page', url);
  }
  return link.href;
}

/** { agentId, url, chat, tab } for such a link of this app, otherwise null; only a web address counts as `url`. */
export function readLink(href, origin = window.location.origin) {
  let link;
  try { link = new URL(href, origin); } catch { return null; }
  const its = (name) => link.searchParams.get(name) || '';
  if (link.origin !== origin || link.pathname !== '/app' || its('tab') !== 'agents' || its('agentView') !== 'browser' || !its('agent')) return null;
  return { agentId: its('agent'), url: isWeb(its('page')) ? its('page') : '', chat: its('pageChat'), tab: Number(its('pageTab')) || 0 };
}

// Kept on the window: the shell and the page may each load a copy of this file (one with ?v=).
const KEY = '__agentBrowserLink';
/** Remembers what a link asks for until its Browser page takes it. */
export const want = (link) => { globalThis[KEY] = link; };
/** The link that asked for the page of `agentId`, once; null when there is none. */
export function takeWanted(agentId) {
  const wanted = globalThis[KEY];
  globalThis[KEY] = null;
  return wanted?.agentId === agentId ? { url: wanted.url, chat: wanted.chat, tab: wanted.tab } : null;
}

/** The chat the person has open with each agent, kept the same way. */
const CHATS = '__agentBrowserChats';
export const setChat = (agentId, chat) => { (globalThis[CHATS] ??= new Map()).set(agentId, chat); };
export const chatOf = (agentId) => globalThis[CHATS]?.get(agentId) || '';
