// Links that open an agent's Browser page (docs/browser-page.md, "A link to it"). The agent gives one
// to the person; in this window it shows the page that is open already, elsewhere it opens the address.

const isWeb = (url) => /^https?:\/\//i.test(url);

/** The link to the Browser page of `agentId`, showing `url` when there is one. */
export function linkTo(agentId, url = '', origin = window.location.origin) {
  const link = new URL('/app', origin);
  for (const [name, value] of [['tab', 'agents'], ['agent', agentId], ['agentView', 'browser']]) link.searchParams.set(name, value);
  if (isWeb(url)) link.searchParams.set('page', url);
  return link.href;
}

/** { agentId, url } for such a link of this app, otherwise null; only a web address counts as `url`. */
export function readLink(href, origin = window.location.origin) {
  let link;
  try { link = new URL(href, origin); } catch { return null; }
  const its = (name) => link.searchParams.get(name) || '';
  if (link.origin !== origin || link.pathname !== '/app' || its('tab') !== 'agents' || its('agentView') !== 'browser' || !its('agent')) return null;
  return { agentId: its('agent'), url: isWeb(its('page')) ? its('page') : '' };
}

// Kept on the window: the shell and the page may each load a copy of this file (one with ?v=).
const KEY = '__agentBrowserLink';
/** Remembers what a link asks for until its Browser page takes it. */
export const want = (link) => { globalThis[KEY] = link; };
/** The address asked for on the page of `agentId`, once; '' when there is none. */
export function takeWanted(agentId) {
  const wanted = globalThis[KEY];
  const url = wanted?.agentId === agentId ? wanted.url : '';
  globalThis[KEY] = null;
  return url;
}
