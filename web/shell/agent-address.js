// The addresses of an agent's pages: /agent/<short name> is its chat, /agent/<short name>/chat/<id> one
// conversation and /agent/<short name>/<page> a settings page. The shell routes with '#/...' inside the app;
// this module turns one into the other. Every other page stays at /app#/<page>.

// A short name, or the agent's id for a link made where only that is known.
const NAME = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;
const PAGE = /^[a-z][a-z-]{0,39}$/;
const SESSION = /^[A-Za-z0-9-]{1,64}$/;

/** What an address under /agent/ names: `{name, page, session}`, or null for any other address. */
export function readAgentPath(pathname) {
  const [, first, name, second, third, ...rest] = String(pathname).replace(/\/$/, '').split('/');
  if (first !== 'agent' || !NAME.test(name || '') || rest.length) return null;
  if (second === undefined) return { name, page: '', session: '' };
  if (second === 'chat') return third === undefined || SESSION.test(third) ? { name, page: '', session: third || '' } : null;
  return third === undefined && PAGE.test(second) ? { name, page: second, session: '' } : null;
}

/** The conversation an address names, in its path or in ?session_id=. */
export function sessionInAddress(href) {
  const url = new URL(href);
  return url.searchParams.get('session_id') || readAgentPath(url.pathname)?.session || '';
}

/** The route the shell shows: the '#/…' of a link just followed, else what the shell drew last. */
export const openRoute = () => (window.location.hash.startsWith('#/') ? window.location.hash.slice(1) : document.body.dataset.route || '');

/** The shell's own route for what `readAgentPath` read, for the agent whose id is `agentId`. */
export const agentRoute = ({ page }, agentId) => (page ? `/agents/${encodeURIComponent(agentId)}/${page}` : '/chat');

export const agentChatPath = (name, session = '') => `/agent/${name}` + (session ? `/chat/${encodeURIComponent(session)}` : '');
export const agentPagePath = (name, page) => `/agent/${name}/${page}`;

/**
 * The address the bar shows for the shell's `route`. `nameOf(id)` gives an agent's short name ('' when unknown),
 * `chatAgent` is the agent of the open chat and `session` its conversation. The chat page carries the
 * conversation in its path; beside any other page it stays in ?session_id=, as the page is what is named.
 */
export function shownAddress(href, { route, nameOf, chatAgent = '', session = '' }) {
  const url = new URL(href);
  url.hash = '';
  const [, page, id, view] = route.split('/');
  const chat = page === 'chat';
  const name = chat ? nameOf(chatAgent) : page === 'agents' && id && id !== 'new' ? nameOf(decodeURIComponent(id)) : '';
  if (session && !(chat && name)) url.searchParams.set('session_id', session);
  else url.searchParams.delete('session_id');
  // A link's old query named another page.
  if (name && (chat || view)) for (const old of ['tab', 'appView', 'agent', 'agentView', 'agentScope']) url.searchParams.delete(old);
  if (name && chat) url.pathname = agentChatPath(name, session);
  else if (name && view) url.pathname = agentPagePath(name, view);
  else {
    if (readAgentPath(url.pathname)) url.pathname = '/app';
    url.hash = '#' + route;
  }
  return url.pathname + url.search + url.hash;
}
