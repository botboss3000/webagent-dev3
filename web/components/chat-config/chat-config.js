// The one browser reader of the chat's configuration. The server resolves each file for a mount
// (app common -> app profile -> the agent's overlay, docs/web-chat-config.md) and returns it
// flat, so nothing in the browser merges base, profile and agent again.
//
//   GET /config/web/chat/<file>?agent=<id>&profile=desktop|mobile|widget
//
// Requests ask the browser to revalidate (`cache: 'no-cache'`): the response carries an ETag, so
// an unchanged file costs a 304 and no body. The last few (agent, profile) pairs also stay in
// memory, so a component reading its file after the mount's revalidation never waits again.
// Revalidation happens on mount, on an agent swap and when the tab regains focus: no polling.
//
// Config absence never removes a surface: a failed fetch logs once and the caller's own
// built-in fallback (or an empty document) is used, and is not remembered, so the next read tries again.

const BASE = '/config/web/chat/';

/** The files whose components an agent may override (footer, header, bubbles, frame). */
export const AGENT_FILES = ['chat-footer.json', 'chat-header.json', 'chat-messages.json', 'chat-sessions.json', 'chat-shell.json'];

/** The files that own no agent-overridable component: every agent reads the app's values. */
export const SHARED_FILES = ['chat-scroll.json', 'chat-session.json', 'screen-wake.json'];

/** How many (profile, agent) pairs stay in memory: this mount, its agent-less pair and a few neighbours. */
export const KEEP_PAIRS = 8;

const pairs = new Map(); // `${profile}|${agent}` -> Map(file -> { doc, tag, fixed })
const inflight = new Map(); // url -> Promise<{ doc, tag }>
const warned = new Set();

const fileName = (file) => (file.endsWith('.json') ? file : `${file}.json`);
const pairKey = (agent, profile) => `${profile}|${agent || ''}`;

/** The request path for one file; without an agent the server answers the app's own values. */
export function chatConfigUrl(file, { agent = '', profile }) {
  const query = new URLSearchParams();
  if (agent) query.set('agent', agent);
  query.set('profile', profile);
  return `${BASE}${fileName(file)}?${query}`;
}

function warnOnce(url, problem) {
  if (warned.has(url)) return;
  warned.add(url);
  console.warn(`chat-config: ${url} ${problem}; using the built-in fallback`);
}

function remember(agent, profile, file, entry) {
  const key = pairKey(agent, profile);
  const files = pairs.get(key) || new Map();
  files.set(fileName(file), entry);
  // Most recently used last; the oldest pair beyond KEEP_PAIRS goes.
  pairs.delete(key);
  pairs.set(key, files);
  while (pairs.size > KEEP_PAIRS) pairs.delete(pairs.keys().next().value);
}

function fetchResolved(url) {
  if (inflight.has(url)) return inflight.get(url);
  const request = fetch(url, { cache: 'no-cache', headers: { accept: 'application/json' } })
    .then(async (response) => {
      if (!response.ok) throw new Error(`answered ${response.status}`);
      const doc = await response.json();
      if (!doc || typeof doc !== 'object' || Array.isArray(doc)) throw new Error('is not a JSON object');
      return { doc, tag: response.headers.get('etag') || JSON.stringify(doc) };
    })
    .finally(() => inflight.delete(url));
  inflight.set(url, request);
  return request;
}

/**
 * The resolved document of one file for (agent, profile). `fresh` revalidates with the server
 * even when it is already in memory. A failure returns the last known document, else `fallback`.
 */
export async function loadChatConfig(file, { agent = '', profile, fallback = {}, fresh = false }) {
  const name = fileName(file);
  const held = pairs.get(pairKey(agent, profile))?.get(name);
  if (held && (held.fixed || !fresh)) {
    remember(agent, profile, name, held);
    return held.doc;
  }
  const url = chatConfigUrl(name, { agent, profile });
  try {
    const entry = await fetchResolved(url);
    remember(agent, profile, name, entry);
    return entry.doc;
  } catch (error) {
    warnOnce(url, error?.message || 'is unreachable');
    return held ? held.doc : fallback;
  }
}

/**
 * Revalidates every file of a mount in parallel (mount, agent swap, tab focus). Resolves to
 * `changed`: whether any file differs from what was held before (false for the first load).
 */
export async function refreshChatConfig({ agent = '', profile, files = AGENT_FILES }) {
  const before = new Map(files.map((file) => [fileName(file), pairs.get(pairKey(agent, profile))?.get(fileName(file))?.tag]));
  await Promise.all(files.map((file) => loadChatConfig(file, { agent, profile, fresh: true })));
  const held = pairs.get(pairKey(agent, profile));
  return files.some((file) => {
    const was = before.get(fileName(file));
    return was !== undefined && held?.get(fileName(file))?.tag !== was;
  });
}

/**
 * Loads documents the page already has (the embed descriptor's `web_chat`) so the mount reads
 * them from memory and never asks the cookie-less iframe's server route. `docs` maps file names to documents.
 */
export function seedChatConfig({ agent = '', profile, docs }) {
  for (const [file, doc] of Object.entries(docs || {})) {
    if (!doc || typeof doc !== 'object' || Array.isArray(doc)) continue;
    remember(agent, profile, file, { doc, tag: null, fixed: true });
    // A file no agent can restyle is read without an agent (see SHARED_FILES).
    if (SHARED_FILES.includes(fileName(file))) remember('', profile, file, { doc, tag: null, fixed: true });
  }
}

/** Forgets everything held (tests, and a sign-out that changes who the agent's overlay applies to). */
export function clearChatConfig() {
  pairs.clear();
  inflight.clear();
  warned.clear();
}

/** The shared recipes with the agent's own laid over them: what `paintSurface` takes as `agentStyles`. */
export const agentStylesOf = (config) => (config?.styles && typeof config.styles === 'object' ? config.styles : undefined);

/**
 * Settles the theme in a resolved value: a `{ light, dark }` pair becomes the side for the
 * active theme, `{ "$none": true }` becomes null (paint nothing), anything else is kept.
 * Surface blocks are left to `paintSurface`, which re-resolves them when the theme changes.
 */
export function themed(value, light) {
  if (Array.isArray(value)) return value.map((item) => themed(item, light));
  if (!value || typeof value !== 'object') return value;
  if (value.$none === true) return null;
  const keys = Object.keys(value);
  if (keys.length && keys.every((key) => key === 'light' || key === 'dark')) return light ? value.light : value.dark;
  return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, themed(item, light)]));
}

/** Whether `element` (else the page) is in its light theme: a data-theme-mode ancestor (the corner
 *  chat's window.theme) wins over the page's own theme (the shell puts `light-mode` on the body). */
export const isLightTheme = (element = null) => {
  const forced = element?.closest?.('[data-theme-mode]')?.dataset.themeMode;
  if (forced) return forced === 'light';
  return typeof document !== 'undefined' && document.body?.classList.contains('light-mode') === true;
};
