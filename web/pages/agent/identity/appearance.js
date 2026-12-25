'use strict';

// Identity → Chat configurator: how chats with this agent look and behave, in the shared settings
// rows (components/config-rows). Two documents are edited: the agent's `web` overlay (its look:
// GET / PATCH /api/v3/agents/{id}/chat-config/web) and its `chat` overlay (behaviour: …/chat-config/
// chat). The rows come from the configuration catalog's descriptors (GET /config/settings?page=
// agent:<id>; the look's in config/web/chat-ui.settings.json, each naming the overlay key it
// changes); a Surface choice picks the layer (Common, or Desktop / Mobile / Widget on top of it).
// Advanced lists every remaining value of either document as raw rows.
//
// Every edit, of either document, goes to a draft held on this page: the save shelf (the
// Abilities page's Reset/Save bar) lists them, and Save sends each changed document as one merge
// patch with the revision the page loaded. A 409 keeps the draft and offers Reload. "Open chat"
// shows a sample conversation in the chat panel with the draft look (chat/preview) and every edit
// redraws it; "Open widget" does the same for the website widget. The plain-words box applies its
// changes at once (through the catalog), then the page rereads both documents and keeps the draft.
import { createSubpage } from '../../../components/subpage-list/subpage-list.js';
import { createActionRow, createConfigList, createNumberRow, createSelectRow, createTextRow } from '../../../components/config-rows/config-rows.js';
import { SURFACES, createComposerBox, createRawRows, createSettingRow, highlight, settingKey, settingTitle,
  webSettingTitle } from '../../../components/config-rows/settings-page.js';
import { diffPaths, draftEffective, draftPatch, getAt, redraft, setAt, styleNameProblem } from '../../../components/appearance-rows/appearance-model.js';
import { mountSaveShelf } from '../../../components/save-shelf/save-shelf.js';
import { withWidgetLayout } from './chat-designer/arrangement.js';
import { LAYOUT_SAVED } from './widget-layout.js';
import { AGENT_FILES, loadChatConfig } from '../../../components/chat-config/chat-config.js';
import { startAgentChat } from '../../../components/agent-chat/agent-chat.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { base64Of } from '../../../components/image-picker/image-file.js';

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};
const button = (label, onClick, className = 'ac-btn ac-btn-sm') => {
  const element = node('button', className, label);
  element.type = 'button';
  element.style.webkitTapHighlightColor = 'transparent';
  element.addEventListener('click', event => { requestTouchVibration(event); onClick(element, event); });
  return element;
};
const words = text => text.replace(/[_-]+/g, ' ').trim();
const capital = text => text.charAt(0).toUpperCase() + text.slice(1);
const SHELF_CSS = '/web/components/save-shelf/save-shelf.css';
const CHAT = 'config/chat/chat-preferences.json';
const WEB = 'agent_web_overlay';
// The chat file that owns each component (docs/web-chat-config.md).
const FILE_OF = {composer: 'chat-footer.json', controls: 'chat-footer.json', chips: 'chat-footer.json', header: 'chat-header.json',
  'bubble.user': 'chat-messages.json', 'bubble.agent': 'chat-messages.json', gutters: 'chat-messages.json', sessions: 'chat-sessions.json', frame: 'chat-shell.json', theme: 'chat-shell.json',
  appearance: 'chat-shell.json', 'widget.layout': 'chat-widget.json', 'widget.window': 'chat-widget.json', 'widget.launcher': 'chat-widget.json'};
// The website chat's layout and size have their rows on the Website chat widget page (widget-layout.js).
const LAYOUT_SETTING = /^web\.widget\.(layout|panel_\w+|window_(width|height)(_unit)?|window_resizable)$/;
// Look rows by the part of the chat they paint, in page order.
const LOOK_AREAS = ['theme', 'appearance', 'composer', 'controls', 'bubble', 'header', 'frame', 'widget'];
const LOOK_TITLES = {theme: 'Theme', appearance: 'Whole-chat appearance', composer: 'Message box', controls: 'Message field',
  bubble: 'Messages', header: 'Header', frame: 'Chat frame', widget: 'Website widget'};
// Behaviour rows by the part of the chat they change ("chat.<area>.…").
const BEHAVIOUR_AREAS = {chat_header: 'Header', main_notes: 'Header', composer: 'Message box', idle_footer: 'Message box',
  active_footer: 'Message box', messages: 'Texts', message_bubbles: 'Message bubbles', user_message_truncation: 'Message bubbles',
  glimmer: 'Message bubbles', message_headings: 'Message bubbles', message_gutters: 'Message buttons',
  gutter_presentation: 'Message buttons', message_spacing: 'Layout', content_max_width: 'Layout', component_panel: 'Layout',
  fade: 'Layout', pill_fade: 'Layout', window: 'Layout', launcher: 'Layout', show_tool_calls: 'Activity',
  show_activity_groups: 'Activity', show_activity_preview: 'Activity', mirror_activity_in_transcript: 'Activity',
  classify_main_messages: 'Activity', fold_main_messages: 'Activity', transcript_window: 'Scrolling',
  user_turn_anchor: 'Scrolling', execution_mode: 'Behaviour', live_reload: 'Behaviour', limits: 'Attachments', screen_display: 'Screen'};
const FIXED = /^chat\.(mobile|widget)\./;
const chatSurfaceOf = setting => setting.params?.surface || setting.params?.layer || setting.id.match(FIXED)?.[1] || 'common';
const behaviourArea = id => { const key = id.replace(FIXED, 'chat.').split('.')[1] || ''; return BEHAVIOUR_AREAS[key] || capital(words(key)); };
const phone = () => window.matchMedia('(max-width: 800px)').matches;
const pointerPath = (pointer, layer) => pointer.replace('{layer}', layer).split('/').slice(1)
  .map(key => key.replace(/~1/g, '/').replace(/~0/g, '~'));
const isNone = value => value !== null && typeof value === 'object' && value.$none === true;

/** The chat files a mount of `profile` reads, resolved with the draft instead of the saved overlay. */
export function draftFiles(saved, effective, overlay, profile) {
  const docs = {};
  for (const [file, doc] of Object.entries(saved)) docs[file] = structuredClone(doc);
  for (const [component, file] of Object.entries(FILE_OF)) {
    const tree = effective.components?.[component]?.[profile];
    if (!tree || !docs[file]) continue;
    Object.assign(docs[file], structuredClone(tree));
  }
  if (overlay.styles) for (const doc of Object.values(docs)) doc.styles = {...(doc.styles || {}), ...overlay.styles};
  return docs;
}

/** Save to JSON's hand-off: every value the draft sets, as the app file, JSON pointer and value
 *  to write there, for an agent to edit by hand and release through the broker. The app files
 *  take a bare null for "paint nothing"; the agent's own styles go into config/web/styles.json. */
export function saveToJsonPrompt(overlay) {
  const lines = diffPaths({}, overlay).map(path => {
    const value = getAt(overlay, path);
    const json = JSON.stringify(isNone(value) ? null : value);
    if (path[0] === 'styles') return `- config/web/styles.json /${path.slice(1).join('/')} = ${json}`;
    return `- config/web/chat/${FILE_OF[path[0]] || '?'} /${path.slice(1).join('/')} = ${json}`;
  });
  return ['Save this chat look into the app\'s own config files, so it becomes the app\'s default, and release it.',
    'Open a broker task (build_work begin, broker_id new). Set each JSON pointer below to exactly the value given,',
    'creating missing objects on the way; leave every other key as it is.', '', ...lines, '',
    'Edit the files by hand and keep their existing formatting (compact one-line objects stay one line; do not',
    're-indent or reorder anything else). Run the checks the release needs, finish, and report the commit.',
    'In the report, show each changed key\'s value before and after, file by file.'].join('\n');
}

/** The look with this agent's images copied to the app's default agent, for Save to JSON: the app's
 *  look then keeps its images whatever later happens to this agent. */
export async function withAppImages(request, overlay) {
  const app = 'shared_default';
  let text = JSON.stringify(overlay);
  const links = new Set(text.match(/\/chat-images\/[\w-]+\/[0-9a-f]{32}\.[a-z]+/g) || []);
  for (const link of links) {
    if (link.startsWith('/chat-images/' + app + '/')) continue;
    const response = await fetch(link);
    if (!response.ok) throw Error('An image this look uses could not be read (' + response.status + ').');
    const saved = await request('/agents/' + app + '/chat-images', 'POST', {data: await base64Of(await response.blob())});
    text = text.replaceAll(link, saved.src);
  }
  return JSON.parse(text);
}

/** The whole look an overlay holds: the preset whose whole patch it contains, else custom or default. */
export function lookOf(overlay, looks) {
  if (!diffPaths({}, overlay).length) return 'default';
  const found = looks.find(look => !diffPaths({}, look.patch).some(path => JSON.stringify(getAt(overlay, path)) !== JSON.stringify(getAt(look.patch, path))));
  return found ? found.id : 'custom';
}

export function renderAppearance(stage, request, {agentId, canManage}) {
  const {body} = createSubpage(stage, {id: 'chat-configurator', title: 'Chat configurator'});
  body.dataset.chatConfigurator = agentId;
  body.append(node('p', 'ac-hint', 'How chats with this agent look and behave. Open the chat or the widget to see a sample '
    + 'conversation with your changes as you make them; Save applies them to every chat. Common applies everywhere; '
    + 'Desktop, Mobile and Widget change a setting on that surface only.'));
  if (!canManage) {
    body.append(node('p', 'ac-hint', 'Only people who manage this agent can change its chats.'));
    return;
  }
  if (!document.querySelector(`link[href="${SHELF_CSS}"]`)) document.head.append(Object.assign(node('link'), {rel: 'stylesheet', href: SHELF_CSS}));
  const webPath = '/agents/' + encodeURIComponent(agentId) + '/chat-config/web';
  const chatPath = '/agents/' + encodeURIComponent(agentId) + '/chat-config/chat';
  const openWidgetPage = () => stage.__settingsRegister?.open('website-chat-widget');
  const status = node('p', 'ac-hint');
  status.setAttribute('role', 'status');
  const banner = node('div', 'apr-banner');
  banner.hidden = true;
  banner.setAttribute('role', 'alert');
  const opens = node('div', 'apr-add apr-open');
  const composerHost = node('div');
  const surfaceHost = node('div');
  const lists = node('div');
  const warnings = node('ul', 'apr-warnings');
  warnings.setAttribute('aria-label', 'Contrast warnings');
  const stylesHost = node('div');
  const advancedLook = node('details', 'stp-unavailable');
  advancedLook.append(node('summary', 'ac-hint', 'Advanced: every appearance value'));
  const advancedChat = node('details', 'stp-unavailable');
  advancedChat.append(node('summary', 'ac-hint', 'Advanced: every chat behaviour value'));
  const actions = node('div', 'apr-actions');
  body.append(opens, composerHost, status, banner, surfaceHost, lists, warnings, stylesHost, advancedLook, advancedChat, actions);

  let web = null; // the saved look document: overlay, inherited, effective, revision
  let chat = null; // the saved behaviour document: overlay, effective, revision
  let draft = {}; // the look overlay as edited here
  let chatDraft = {}; // the behaviour overlay as edited here
  let effective = null; // draftEffective of the look draft
  let settings = []; // the catalog's descriptors for this agent's page
  let pointers = new Map(); // look setting id → {pointer, overlay_pointer}
  let looks = []; // config/web/looks.json presets
  let surface = 'common';
  const rows = new Map(); // setting key → row element, for the plain-words box

  const showWarnings = list => {
    warnings.replaceChildren(...(list || []).map(text => node('li', '', text)));
    warnings.hidden = !(list || []).length;
  };
  const titled = path => path.map(part => capital(words(part))).join(' › ');

  // ---- the drafts
  function changed() {
    effective = draftEffective(web.inherited, draft, web.effective);
    const lookChanges = diffPaths(web.overlay, draft).map(path => ({
      label: (path[0] === 'styles' ? 'Style ' : '') + titled(path[0] === 'styles' ? path.slice(1) : [path[0], ...path.slice(1)]),
      undo: async () => { setAt(draft, path, getAt(web.overlay, path)); changed(); },
    }));
    const chatChanges = diffPaths(chat.overlay, chatDraft).map(path => ({
      label: 'Behaviour ' + titled(path),
      undo: async () => { setAt(chatDraft, path, getAt(chat.overlay, path)); changed(); },
    }));
    shelf.set({changes: [...lookChanges, ...chatChanges]});
    draw();
    schedulePreview();
  }
  const shelf = mountSaveShelf(body, {
    leavePrompt: 'The chat configurator has unsaved changes. Leave it?',
    async onReset() { draft = structuredClone(web.overlay); chatDraft = structuredClone(chat.overlay); changed(); },
    async onSave() {
      try {
        if (diffPaths(web.overlay, draft).length) {
          web = await request(webPath, 'PATCH', {patch: draftPatch(web.overlay, draft), expected_revision: web.revision});
          draft = structuredClone(web.overlay);
          showWarnings(web.warnings);
        }
        if (diffPaths(chat.overlay, chatDraft).length) {
          chat = await request(chatPath, 'PATCH', {patch: draftPatch(chat.overlay, chatDraft), expected_revision: chat.revision});
          chatDraft = structuredClone(chat.overlay);
        }
        banner.hidden = true;
        changed();
        status.textContent = 'Saved for this agent.';
      } catch (failure) {
        if (failure.status === 409) { banner.hidden = false; throw Error('This agent’s chat settings changed elsewhere: reload, then save again.'); }
        throw failure;
      }
    },
  });

  // ---- the rows
  const lookValue = setting => {
    const where = pointers.get(setting.id);
    const layer = setting.params?.layer || 'common';
    const own = getAt(draft, pointerPath(where.overlay_pointer, layer));
    return {own, value: own !== undefined ? own : getAt(effective, pointerPath(where.pointer, layer))};
  };
  // A look row: its value from the draft, an edit into the draft at its overlay key.
  function lookRow(list, setting) {
    const where = pointers.get(setting.id);
    if (!where) return;
    const path = pointerPath(where.overlay_pointer, setting.params?.layer || 'common');
    const {own, value} = lookValue(setting);
    const row = createSettingRow(list, {...setting, value, source: own === undefined ? 'app' : 'agent'}, {
      title: webSettingTitle(setting),
      onSave: async next => { setAt(draft, path, setting.type === 'colour' && next === 'none' ? {$none: true} : next); changed(); },
    });
    if (!row) return;
    rows.set(settingKey(setting), row.row);
    if (own !== undefined) row.row.querySelector('.ac-ability-label')?.append(button('Use app value', () => { setAt(draft, path, undefined); changed(); }));
  }
  // A behaviour row: chat settings name their chat.json key by id ("chat.<a>.<b>" → /a/b).
  function behaviourRow(list, setting) {
    const path = (setting.overlay_pointer || setting.pointer || '').split('/').slice(1);
    const where = path.length ? path : setting.id.replace(FIXED, 'chat.').split('.').slice(1);
    const own = getAt(chatDraft, where);
    const value = own !== undefined ? own : getAt(chat.effective, where) ?? setting.value;
    const row = createSettingRow(list, {...setting, value, source: own === undefined ? 'app' : 'agent'}, {
      title: settingTitle(setting, false),
      onSave: async next => { setAt(chatDraft, where, next); changed(); },
    });
    if (!row) return;
    rows.set(settingKey(setting), row.row);
    if (own !== undefined) row.row.querySelector('.ac-ability-label')?.append(button('Use app value', () => { setAt(chatDraft, where, undefined); changed(); }));
  }

  function draw() {
    rows.clear();
    lists.replaceChildren();
    // The whole look applies to every surface: a preset merged into the draft, or default for none.
    const lookList = createConfigList(lists, {label: 'Whole look'});
    const current = lookOf(withWidgetLayout(draft), looks);
    const options = [['default', 'Default (the app’s look)'], ...looks.map(look => [look.id, look.label || capital(words(look.id))])];
    if (current === 'custom') options.unshift(['custom', 'Custom']);
    createSelectRow(lookList, {title: 'Whole look', value: current, options,
      hint: 'A starting point for every surface. Rows below then change single values on top of it.',
      onSave: async next => {
        if (next === 'custom') return;
        const look = looks.find(item => item.id === next);
        draft = next === 'default' ? withWidgetLayout({}, draft) : setAtMerged(structuredClone(draft), look.patch);
        changed();
      }});
    const layerOf = setting => setting.params?.layer || 'common';
    for (const area of LOOK_AREAS) {
      const list = settings.filter(setting => setting.owner === WEB && setting.id !== 'web.look' && !setting.unavailable
        && !LAYOUT_SETTING.test(setting.id) && setting.id.split('.')[1] === area && layerOf(setting) === surface);
      if (!list.length) continue;
      lists.append(node('div', 'ac-label stp-area', LOOK_TITLES[area]));
      const frame = createConfigList(lists, {label: LOOK_TITLES[area]});
      for (const setting of list) lookRow(frame, setting);
      if (area === 'widget') createActionRow(frame, {title: 'Layout and size', hint: 'Floating window or side panel, and how big each is.',
        actions: [{label: 'Website chat widget', onClick: openWidgetPage}]});
    }
    const areas = new Map();
    for (const setting of settings.filter(s => s.owner === CHAT && !s.unavailable && chatSurfaceOf(s) === surface)) {
      const name = behaviourArea(setting.id);
      if (!areas.has(name)) areas.set(name, []);
      areas.get(name).push(setting);
    }
    if (areas.size) lists.append(node('div', 'ac-label apr-section', 'Behaviour'));
    for (const [name, list] of areas) {
      lists.append(node('div', 'ac-label stp-area', name));
      const frame = createConfigList(lists, {label: name});
      for (const setting of list) behaviourRow(frame, setting);
    }
    drawStyles();
    if (advancedLook.open) drawAdvancedLook();
    if (advancedChat.open) drawAdvancedChat();
  }
  // A preset's patch laid over the draft (merge, as the server's look save does).
  function setAtMerged(target, patch) {
    for (const path of diffPaths({}, patch)) setAt(target, path, getAt(patch, path));
    return target;
  }

  // ---- agent-defined styles: name + border, backdrop blur, radius
  let styleError = '';
  function drawStyles() {
    stylesHost.replaceChildren();
    const names = Object.keys(draft.styles || {}).sort();
    stylesHost.append(node('div', 'ac-label stp-area', 'Styles of your own'));
    stylesHost.append(node('p', 'ac-hint', 'A style is a recipe for a surface: its border, blur and corner radius. Define one '
      + 'here, then pick it as the Style of a message box, bubble or header button.'));
    for (const name of names) {
      const list = createConfigList(stylesHost, {label: name});
      const recipe = draft.styles[name];
      const set = (path, value) => { setAt(draft, ['styles', name, ...path], value); changed(); };
      createSelectRow(list, {title: name + ' › Border', value: recipe.border || '', options: [['', 'Not set'], ['none', 'None'], ['line', 'Line']],
        onSave: async next => set(['border'], next || undefined)});
      createNumberRow(list, {title: name + ' › Backdrop blur', value: recipe.backdrop?.blur_px ?? '', min: 0, max: 40, unit: 'px',
        onSave: async next => set(['backdrop', 'blur_px'], next === '' ? undefined : Number(next))});
      createNumberRow(list, {title: name + ' › Corner radius', value: recipe.radius_px ?? '', min: 0, max: 64, unit: 'px',
        onSave: async next => set(['radius_px'], next === '' ? undefined : Number(next))});
      list.parentElement?.append(button('Remove style ' + name, () => { setAt(draft, ['styles', name], undefined); changed(); }));
    }
    const add = createConfigList(stylesHost, {label: 'Add a style'});
    const field = createTextRow(add, {title: 'New style', value: '', placeholder: 'e.g. agent_glass', maxLength: 40, stacked: true,
      hint: styleError || 'Lowercase letters, digits and underscores.',
      onSave: async next => {
        const name = next.trim();
        styleError = styleNameProblem(name, names);
        if (styleError) { drawStyles(); throw Error(styleError); }
        setAt(draft, ['styles', name], {border: 'line'});
        changed();
      }});
    field.control.dataset.field = 'new-style';
  }

  // ---- advanced: every value of either document as raw rows
  function drawAdvancedLook() {
    advancedLook.querySelectorAll(':scope > :not(summary)').forEach(item => item.remove());
    advancedLook.append(node('p', 'ac-hint', 'Every appearance value for the chosen surface, by its key names. Changes go into the draft.'));
    for (const [component, layers] of Object.entries(effective.components || {})) {
      const tree = layers?.[surface];
      if (!tree || typeof tree !== 'object') continue;
      const section = node('details', 'stp-unavailable');
      section.append(node('summary', 'ac-hint', component));
      advancedLook.append(section);
      section.addEventListener('toggle', () => {
        if (!section.open || section.dataset.drawn) return;
        section.dataset.drawn = '1';
        createRawRows(createConfigList(section, {label: component}), tree, '/' + component + '/' + surface, {
          own: pointer => getAt(draft, pointer.split('/').slice(1)) !== undefined,
          onSave: async (pointer, value) => { setAt(draft, pointer.split('/').slice(1), value); changed(); },
        });
      });
    }
  }
  function drawAdvancedChat() {
    advancedChat.querySelectorAll(':scope > :not(summary)').forEach(item => item.remove());
    advancedChat.append(node('p', 'ac-hint', 'Raw values from chat.json, by their key names. Changes go into the draft.'));
    for (const [part, value] of Object.entries(chat.effective || {})) {
      if (!value || typeof value !== 'object' || Array.isArray(value)) continue;
      const section = node('details', 'stp-unavailable');
      section.append(node('summary', 'ac-hint', capital(words(part))));
      advancedChat.append(section);
      section.addEventListener('toggle', () => {
        if (!section.open || section.dataset.drawn) return;
        section.dataset.drawn = '1';
        createRawRows(createConfigList(section, {label: part}), layOver(value, chatDraft[part]), '/' + part, {
          own: pointer => getAt(chatDraft, pointer.split('/').slice(1)) !== undefined,
          onSave: async (pointer, next) => { setAt(chatDraft, pointer.split('/').slice(1), next); changed(); },
        });
      });
    }
  }
  const layOver = (base, patch) => {
    if (patch === undefined) return base;
    if (!patch || typeof patch !== 'object' || Array.isArray(patch) || !base || typeof base !== 'object') return patch;
    const out = {...base};
    for (const [key, value] of Object.entries(patch)) out[key] = layOver(base[key], value);
    return out;
  };
  advancedLook.addEventListener('toggle', () => { if (advancedLook.open && effective) drawAdvancedLook(); });
  advancedChat.addEventListener('toggle', () => { if (advancedChat.open && chat) drawAdvancedChat(); });

  // ---- surface choice and the plain-words box
  const surfaceRow = createSelectRow(createConfigList(surfaceHost, {label: 'Surface'}), {title: 'Surface',
    hint: 'Which chat the rows below change. Common applies to every surface.', options: SURFACES, value: surface,
    onSave: async value => { surface = value; draw(); }});
  surfaceRow.control.dataset.field = 'chat-surface';
  createComposerBox(composerHost, {request, page: 'agent:' + agentId,
    placeholder: 'e.g. "bigger message text and hide the header on phones"',
    onOpen: (id, params = {}) => {
      if (LAYOUT_SETTING.test(id)) { openWidgetPage(); return; }
      const chosen = params.layer || params.surface;
      if (chosen && chosen !== surface) { surface = chosen; surfaceRow.setValue(chosen); draw(); }
      const row = rows.get(settingKey({id, params})) || rows.get(id);
      if (row) highlight(row);
    },
    // A change applied from the box is saved at once; reread both documents and keep the draft.
    onApplied: () => load()});

  // ---- the mock chat and widget
  let savedFiles = null; // profile → {file → resolved document with the saved overlay}
  async function loadSavedFiles() {
    const files = [...AGENT_FILES, 'chat-widget.json'];
    const entries = await Promise.all(['desktop', 'mobile', 'widget'].map(async profile => [profile,
      Object.fromEntries(await Promise.all(files.map(async file => [file, await loadChatConfig(file, {agent: agentId, profile, fresh: true})])))]));
    savedFiles = Object.fromEntries(entries);
  }
  const docsNow = () => {
    const overlay = structuredClone(draft);
    const now = effective;
    const files = savedFiles;
    return profile => draftFiles(files[profile] || {}, now, overlay, profile);
  };
  let previewTimer = 0;
  function schedulePreview() {
    clearTimeout(previewTimer);
    previewTimer = setTimeout(async () => {
      if (!savedFiles) return;
      const preview = await import('../../../chat/preview/preview.js');
      if (preview.previewOpen()) await preview.updatePreview(docsNow());
      const widget = await import('../../../chat/preview/widget-preview.js');
      if (widget.widgetPreviewOpen()) await widget.openWidgetPreview({agentId, meta: meta(), docs: docsNow()});
    }, 250);
  }
  const meta = () => {
    const agent = document.querySelector('.identity-profile-name')?.textContent || '';
    return {name: agent || agentId, avatar_color: ''};
  };
  const openChat = button('Open chat', async element => {
    element.disabled = true;
    try {
      if (!savedFiles) await loadSavedFiles();
      const preview = await import('../../../chat/preview/preview.js');
      const route = location.href;
      if (phone()) {
        // The shell slides the chat view in; openPreview waits for the page it mounts.
        document.dispatchEvent(new CustomEvent('shell:chat'));
      } else if (document.body.classList.contains('chat-hidden')) {
        document.dispatchEvent(new CustomEvent('shell:chat'));
      }
      if (!await preview.openPreview({agentId, meta: meta(), docs: docsNow(), route})) status.textContent = 'The chat panel is not available here.';
    } catch (failure) {
      status.textContent = 'The sample chat could not open: ' + failure.message;
    } finally {
      element.disabled = false;
    }
  }, 'ac-btn');
  const openWidget = button('Open widget', async element => {
    element.disabled = true;
    try {
      if (!savedFiles) await loadSavedFiles();
      const {openWidgetPreview} = await import('../../../chat/preview/widget-preview.js');
      await openWidgetPreview({agentId, meta: meta(), docs: docsNow()});
    } catch (failure) {
      status.textContent = 'The widget preview could not open: ' + failure.message;
    } finally {
      element.disabled = false;
    }
  }, 'ac-btn');
  opens.append(openChat, openWidget);

  // ---- back to the app's values, as drafts the shelf can still undo
  actions.append(
    button('Use the app’s look for everything', () => {
      draft = withWidgetLayout({}, draft);
      changed();
      status.textContent = 'Every look change is back to the app’s value in the draft. Save to apply it.';
    }, 'ac-btn'),
    button('Use the app’s behaviour for everything', () => {
      chatDraft = {};
      changed();
      status.textContent = 'Every behaviour change is back to the app’s value in the draft. Save to apply it.';
    }, 'ac-btn'));

  // ---- Save to JSON (app administrators): the draft look into the app's own files, through an
  // agent chat that edits them and releases them with the broker. The agent's overlay is untouched.
  const jsonHost = node('div', 'apr-json');
  jsonHost.hidden = true;
  actions.append(jsonHost);
  const handoff = node('textarea', 'ac-input apr-json-text');
  handoff.readOnly = true;
  handoff.rows = 8;
  handoff.setAttribute('aria-label', 'Save to JSON hand-off');
  handoff.hidden = true;
  const jsonStatus = node('p', 'ac-hint');
  jsonStatus.setAttribute('role', 'status');
  const jsonButton = button('Save to JSON…', async element => {
    if (!diffPaths({}, draft).length) { jsonStatus.textContent = 'The draft sets nothing: there is nothing to write into the app files.'; return; }
    element.disabled = true;
    jsonStatus.textContent = 'Starting an agent chat…';
    let text = '';
    try {
      text = saveToJsonPrompt(await withAppImages(request, draft));
      const started = await startAgentChat(request, text);
      jsonStatus.textContent = 'Sent to a new agent chat, which edits the files and releases them. ';
      jsonStatus.append(Object.assign(node('a', '', 'Open the chat'), {href: started.url}));
      handoff.hidden = true;
    } catch (failure) {
      jsonStatus.textContent = 'Could not start the chat (' + failure.message + ').' + (text ? ' Copy this hand-off into an agent chat:' : '');
      handoff.value = text;
      handoff.hidden = !text;
    } finally {
      element.disabled = false;
    }
  }, 'ac-btn');
  const copyButton = button('Copy hand-off', async () => {
    try { handoff.value = saveToJsonPrompt(await withAppImages(request, draft)); }
    catch (failure) { jsonStatus.textContent = failure.message; return; }
    handoff.hidden = false;
    try { await navigator.clipboard.writeText(handoff.value); jsonStatus.textContent = 'Hand-off copied: paste it into an agent chat.'; }
    catch { handoff.select(); jsonStatus.textContent = 'Select the hand-off below and copy it.'; }
  }, 'ac-btn');
  jsonHost.append(node('p', 'ac-hint', 'Save to JSON (administrators): make this look the app’s default for every agent by '
    + 'writing it into the app’s config files. An agent chat edits them and releases them; this agent’s own settings stay as they are.'),
    jsonButton, copyButton, jsonStatus, handoff);
  void request('/auth/me').then(me => { jsonHost.hidden = me?.is_admin !== true; }).catch(() => {});

  // ---- loading: a reload keeps the drafts and compares them with the latest saved documents
  async function load() {
    status.textContent = '';
    const first = !web;
    const [nextWeb, nextChat, catalog, descriptors, presets] = await Promise.all([request(webPath), request(chatPath),
      request('/config/settings?page=' + encodeURIComponent('agent:' + agentId)),
      first ? fetch('/config/web/chat-ui.settings.json', {cache: 'no-store'}).then(r => r.json()).catch(() => ({settings: []})) : null,
      first ? fetch('/config/web/looks.json', {cache: 'no-store'}).then(r => r.json()).catch(() => ({looks: []})) : null]);
    if (descriptors) pointers = new Map((descriptors.settings || []).filter(item => item.overlay_pointer).map(item => [item.id, item]));
    if (presets) looks = presets.looks || [];
    if (first) { draft = structuredClone(nextWeb.overlay); chatDraft = structuredClone(nextChat.overlay || {}); }
    web = nextWeb;
    chat = {...nextChat, overlay: nextChat.overlay || {}};
    settings = catalog.settings || [];
    banner.hidden = true;
    showWarnings(web.warnings);
    changed();
  }
  banner.append(node('span', '', 'This agent’s chat settings were changed elsewhere (another tab or person). Reload to compare your draft with the latest, then save again.'),
    button('Reload', async element => {
      element.disabled = true;
      try { await load(); } catch (failure) { status.textContent = 'Reload failed: ' + failure.message; } finally { element.disabled = false; }
    }));

  // The Website chat widget page saved a layout or size: the draft moves onto it, so saving the draft does not undo it.
  stage.addEventListener(LAYOUT_SAVED, event => {
    if (!web) return;
    draft = redraft(web.overlay, draft, event.detail.overlay);
    web = event.detail;
    changed();
  });
  void load().catch(failure => {
    status.textContent = failure.status === 404 ? 'You cannot change this agent’s chats.' : 'Chat settings unavailable: ' + failure.message;
    lists.hidden = surfaceHost.hidden = actions.hidden = opens.hidden = composerHost.hidden = true;
  });
}
