// Options shelf lab: the real chat panel, mounted as the phone's chat page on a sample session,
// to try the Chat options bottom sheet (chat/controls/chat-options/panel.js) before it ships.
// The bar switches the theme, the chat's design (the Chat style templates an agent's Identity →
// Profile page applies, laid over the app's files as the agent overlay is), the phone's panel
// (sheet or the desktop popover), picks which panel
// shows above the composer (approvals, mode switches, access requests, recovery, notices) and resets
// the sample. On a wide screen the page shows itself in a phone-sized frame, so the phone's layout
// and media queries apply inside it.

import { answerApi, repo } from './paths.js';
import { labApi, labTransport, SESSION } from './fixtures.js';
import { VIEWS, showAbove } from './above.js';

const params = new URLSearchParams(location.search);
const framed = params.get('frame') === '1';
const THEME_KEY = 'options-shelf-lab-theme';
const SURFACE_KEY = 'options-shelf-lab-surface';
const ABOVE_KEY = 'options-shelf-lab-above';
const DESIGN_KEY = 'options-shelf-lab-design';
const design = () => localStorage.getItem(DESIGN_KEY) || '';

answerApi(async (path) => labApi(path));

const theme = () => localStorage.getItem(THEME_KEY) || (matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark');
const surface = () => (localStorage.getItem(SURFACE_KEY) === 'popover' ? 'popover' : 'shelf');
const above = () => (VIEWS.some(([key]) => key === localStorage.getItem(ABOVE_KEY)) ? localStorage.getItem(ABOVE_KEY) : 'none');
function applyTheme() {
  document.body.classList.toggle('light-mode', theme() === 'light');
  document.documentElement.style.colorScheme = theme();
}

/* ── Chat config: the app's files resolved here as the server does (common, then the profile) ── */

const FILES = ['chat-footer.json', 'chat-header.json', 'chat-messages.json', 'chat-shell.json', 'chat-scroll.json', 'chat-session.json', 'screen-wake.json'];
const none = (value) => value && typeof value === 'object' && !Array.isArray(value) && Object.keys(value).length === 1 && value.$none === true;
const clean = (value) => (none(value) ? null : Array.isArray(value) ? value.map(clean)
  : value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key, clean(item)])) : value);
const keyed = (items) => items.length > 0 && items.every((item) => typeof item?.id === 'string');
/* Profile over common: objects key by key, lists of items with ids item by item, else replace. */
function merge(base, over) {
  if (none(over)) return null;
  if (base && over && typeof base === 'object' && typeof over === 'object' && !Array.isArray(base) && !Array.isArray(over)) {
    const out = { ...base };
    for (const [key, value] of Object.entries(over)) out[key] = key in base ? merge(base[key], value) : clean(value);
    return out;
  }
  if (Array.isArray(base) && Array.isArray(over) && keyed(base) && keyed(over)) {
    const out = [];
    for (const item of base) {
      const next = over.find((row) => row.id === item.id);
      if (!next) out.push(item);
      else if (next.removed !== true) { const { removed, ...rest } = next; out.push(merge(item, rest)); }
    }
    for (const next of over) if (next.removed !== true && !base.some((item) => item.id === next.id)) out.push(clean(next));
    return out;
  }
  return clean(over);
}
/* An agent overlay over the app's levels (the server's web_config.rs merge with `agent` set): as
   merge(), but a `rows` layout the agent replaced keeps every control the app had laid out (the
   lost ones go to the last row's right cell), unless the file sets `rows_may_drop` (the header):
   then only its `rows_keep` ones come back, in the second row's right cell. */
function mergeAgent(base, over) {
  if (none(over)) return null;
  if (base && over && typeof base === 'object' && typeof over === 'object' && !Array.isArray(base) && !Array.isArray(over)) {
    const out = { ...base };
    for (const [key, value] of Object.entries(over)) {
      if (!(key in base)) { out[key] = clean(value); continue; }
      out[key] = mergeAgent(base[key], value);
      if (key !== 'rows') continue;
      if (base.rows_may_drop !== true) appendMissing(base[key], out[key]);
      else out[key] = returnKept(base.rows_keep || [], out[key]);
    }
    return out;
  }
  return merge(base, over);
}
const rowIds = (rows, found = new Set()) => {
  if (Array.isArray(rows)) rows.forEach((row) => rowIds(row, found));
  else if (rows && typeof rows === 'object') {
    for (const [key, value] of Object.entries(rows)) {
      if (['left', 'center', 'right'].includes(key)) (Array.isArray(value) ? value : []).forEach((id) => typeof id === 'string' && found.add(id));
      else rowIds(value, found);
    }
  }
  return found;
};
function returnKept(kept, after) {
  const has = rowIds(after);
  const lost = kept.filter((id) => !has.has(id));
  if (!lost.length) return after;
  const rows = Array.isArray(after) ? [...after] : [];
  while (rows.length < 2) rows.push({ left: [], center: [], right: [] });
  rows[1] = { ...rows[1], right: [...(rows[1].right || []), ...lost] };
  return rows;
}
function appendMissing(before, after) {
  const has = rowIds(after);
  const lost = [...rowIds(before)].filter((id) => !has.has(id)).sort();
  if (!lost.length || !after || typeof after !== 'object') return;
  const last = Array.isArray(after) ? after.at(-1)
    : Object.entries(after).sort(([a], [b]) => (Number(a) || 0) - (Number(b) || 0)).at(-1)?.[1];
  if (last && typeof last === 'object' && !Array.isArray(last)) last.right = [...(Array.isArray(last.right) ? last.right : []), ...lost];
}
const layer = (doc, name) => (doc?.[name] && typeof doc[name] === 'object' ? doc[name] : {});

let raw = null;
async function chatDocs(profile, phoneSurface, overlay = null) {
  raw ??= Object.fromEntries(await Promise.all(FILES.map(async (file) => {
    const response = await fetch(repo('/config/web/chat/' + file));
    return [file, response.ok ? await response.json() : {}];
  })));
  const docs = Object.fromEntries(FILES.map((file) => [file, merge(layer(raw[file], 'common'), layer(raw[file], profile))]));
  // An agent overlay is keyed by component (each app file's `components` block names the ones it
  // owns), then layer; it goes over the app's levels: its common layer, then the profile's.
  for (const [component, layers] of Object.entries(overlay || {})) {
    const file = FILES.find((name) => raw[name]?.components && component in raw[name].components);
    if (!file || !layers || typeof layers !== 'object') continue;
    for (const level of ['common', profile]) if (layers[level]) docs[file] = mergeAgent(docs[file], layers[level]);
  }
  const footer = docs['chat-footer.json'];
  footer.controls = { ...footer.controls, 'chat-options': { ...footer.controls?.['chat-options'], phone_surface: phoneSurface } };
  return docs;
}

/* ── Designs: the Chat style templates (web/pages/new-agent/templates/) ── */

let designs = null;
/** [{id, name, description}] in the picker's order, from the templates' index. */
async function designList() {
  designs ??= fetch(repo('/web/pages/new-agent/templates/index.json'))
    .then((response) => (response.ok ? response.json() : { templates: [] }))
    .then((index) => index.templates || [])
    .catch(() => []);
  return designs;
}
/** The picked template's name and overlay, or none for the app's own look. */
async function designOverlay(id) {
  if (!id) return { name: '', overlay: null };
  const response = await fetch(repo('/web/pages/new-agent/templates/' + encodeURIComponent(id) + '.json'));
  if (!response.ok) return { name: '', overlay: null };
  const doc = await response.json();
  return { name: doc.name || '', overlay: doc.overlay || null };
}

/* ── The chat ── */

let mounted = 0;
async function mount() {
  const host = document.getElementById('lab-chat');
  const picked = await designOverlay(design());
  // The agent takes the design's name, as the template's own agent had it.
  const meta = { name: picked.name || 'Lab agent', avatar_color: '#7c6cf0' };
  const agentId = 'lab~' + surface() + (design() ? '~' + design() : '');
  const { seedChatConfig } = await import('../../../components/chat-config/chat-config.js');
  for (const profile of ['mobile', 'desktop']) seedChatConfig({ agent: agentId, profile, docs: await chatDocs(profile, surface(), picked.overlay) });
  const { mountChat } = await import('../../chat.js');
  const turn = ++mounted;
  host.dataset.chatMount = '';
  host.dataset.chatSecondary = '1';
  await mountChat(host, 'mobile', agentId, labTransport({ agentId, meta, log: (path, method) => console.info('lab: no sample answer for', method, path) }),
    { id: SESSION, agent_id: agentId, title: 'Options shelf lab' }, meta);
  if (turn !== mounted) return;
  // The header's menu button opens the app's sidebar, which the lab has none of.
  host.querySelector('.chat-panel-head [data-chat-control="sidebar"]')?.setAttribute('aria-disabled', 'true');
  // The session's panels band mounts a moment after the chat; draw the picked panel once it is there.
  for (let tries = 0; tries < 50 && !host.querySelector('#chat-action-panel'); tries++) await new Promise((done) => setTimeout(done, 100));
  if (turn === mounted) await drawAbove();
}

/* The picked panel above the composer, in this page's chat (the framed copy's, in the desk view). */
async function drawAbove() {
  const host = document.getElementById('lab-chat');
  if (host?.querySelector('#chat-action-panel')) await showAbove(host, above(), SESSION);
}

/* ── The bar ── */

function bar() {
  const strip = document.getElementById('lab-bar');
  const button = (label, pressed, run) => {
    const node = document.createElement('button');
    node.type = 'button';
    node.className = 'lab-chip';
    node.textContent = label;
    node.setAttribute('aria-pressed', String(pressed));
    node.addEventListener('click', run);
    return node;
  };
  const group = (name, ...buttons) => {
    const box = document.createElement('div');
    box.className = 'lab-group';
    box.setAttribute('role', 'group');
    box.setAttribute('aria-label', name);
    box.append(...buttons);
    return box;
  };
  const draw = () => {
    strip.replaceChildren(
      group('Theme',
        button('Dark', theme() === 'dark', () => { localStorage.setItem(THEME_KEY, 'dark'); applyTheme(); draw(); tellFrame(); }),
        button('Light', theme() === 'light', () => { localStorage.setItem(THEME_KEY, 'light'); applyTheme(); draw(); tellFrame(); })),
      group('Design', designPicker()),
      group('Panel on the phone',
        button('Sheet', surface() === 'shelf', () => { localStorage.setItem(SURFACE_KEY, 'shelf'); draw(); reload(); }),
        button('Popover', surface() === 'popover', () => { localStorage.setItem(SURFACE_KEY, 'popover'); draw(); reload(); })),
      group('Above the composer', picker(), button('‹', false, () => step(-1)), button('›', false, () => step(1))),
      group('Sample', button('Reset', false, () => reload())),
    );
  };
  // The app's own look, then each Chat style template; a pick redraws the chat in that design.
  const designPicker = () => {
    const select = document.createElement('select');
    select.className = 'lab-select';
    select.setAttribute('aria-label', 'Chat design');
    select.append(new Option('App default', '', false, !design()));
    void designList().then((list) => {
      for (const row of list) select.append(new Option(row.name + ' (' + row.description + ')', row.id, false, row.id === design()));
    });
    select.addEventListener('change', () => { localStorage.setItem(DESIGN_KEY, select.value); reload(); });
    return select;
  };
  // One option per panel, grouped by kind; the arrows step through them in order.
  const picker = () => {
    const select = document.createElement('select');
    select.className = 'lab-select';
    select.setAttribute('aria-label', 'Panel above the composer');
    let box = select;
    for (const [key, label, kind] of VIEWS) {
      if (kind && box.label !== kind) { box = Object.assign(document.createElement('optgroup'), { label: kind }); select.append(box); }
      box.append(new Option(label, key, false, key === above()));
    }
    select.addEventListener('change', () => pick(select.value));
    return select;
  };
  const pick = (key) => { localStorage.setItem(ABOVE_KEY, key); draw(); tellAbove(); };
  const step = (by) => {
    const index = VIEWS.findIndex(([key]) => key === above());
    pick(VIEWS[(index + by + VIEWS.length) % VIEWS.length][0]);
  };
  draw();
}

const tellAbove = () => {
  if (frame()) frame().contentWindow?.postMessage({ lab: 'above' }, location.origin);
  else void drawAbove();
};

const frame = () => document.getElementById('lab-frame');
const tellFrame = () => frame()?.contentWindow?.postMessage({ lab: 'theme' }, location.origin);
function reload() {
  if (frame()) frame().contentWindow.location.reload();
  else location.reload();
}

window.addEventListener('message', (event) => {
  if (event.origin === location.origin && event.data?.lab === 'theme') applyTheme();
  if (event.origin === location.origin && event.data?.lab === 'above') void drawAbove();
});
window.addEventListener('storage', (event) => { if (event.key === THEME_KEY) applyTheme(); });

applyTheme();
const wide = !framed && matchMedia('(min-width: 801px)').matches;
document.body.dataset.lab = framed ? 'framed' : wide ? 'desk' : 'phone';
if (!framed) bar();
if (wide) {
  // A phone-sized copy of this page, so the phone's layout and media queries apply inside it.
  const url = new URL(location.href);
  url.searchParams.set('frame', '1');
  const iframe = Object.assign(document.createElement('iframe'), { id: 'lab-frame', src: url.href, title: 'Phone preview' });
  document.getElementById('lab-stage').replaceChildren(iframe);
} else {
  void mount().catch((error) => {
    document.getElementById('lab-chat').textContent = 'The lab could not mount the chat: ' + error.message;
    console.error(error);
  });
}
