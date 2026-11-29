'use strict';

// Identity → Chat customization: this agent's own chat.json values (its chat overlay, merged
// over the app's chat.json for this agent's chats) and the look of its web chat (the
// agent_web_overlay store, served by config/web/chat/*.json). The composer box turns a request
// in plain words into the matching settings and changes; the rows below show every described
// chat setting for one surface at a time (Common, Desktop, Mobile, Widget) plus the chat's
// appearance, each marked with where its value comes from and, when this agent overrides it, a
// Use app value action. The whole-look row sits above the surfaces: a look applies to all of
// them. Advanced lists every remaining chat.json value, drawn from its JSON type, saved through
// the same overlay (PATCH /agents/{id}/chat-config/chat).
import { createSubpage } from '../../../ui-components/shared/subpage-list/subpage-list.js';
import { createConfigList, createSelectRow } from '../../../ui-components/shared/config-rows/config-rows.js';
import { SURFACES, createComposerBox, createRawRows, createSettingRow, createSettingsStore, highlight, settingKey,
  settingTitle, webSettingTitle } from '../../../ui-components/shared/config-rows/settings-page.js';
import { requestTouchVibration } from '../../../ui-components/shared/vibrate/vibrate.js';

const CHAT = 'config/chat/chat.json';
// The web chat's appearance overlay (its own store, not an overlaid config file).
const WEB = 'agent_web_overlay';
const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};
const words = text => text.replace(/[_-]+/g, ' ').trim();
const capital = text => text.charAt(0).toUpperCase() + text.slice(1);
// Area headings: a chat setting id's second part ("chat.<area>.…").
const AREAS = {chat_header: 'Header', main_notes: 'Header', composer: 'Message box', idle_footer: 'Message box',
  active_footer: 'Message box', messages: 'Texts', message_bubbles: 'Message bubbles',
  user_message_truncation: 'Message bubbles', glimmer: 'Message bubbles', message_headings: 'Message bubbles',
  message_gutters: 'Message buttons', gutter_presentation: 'Message buttons', message_spacing: 'Layout',
  content_max_width: 'Layout', component_panel: 'Layout', fade: 'Layout', pill_fade: 'Layout', window: 'Layout',
  launcher: 'Layout', show_tool_calls: 'Activity', show_activity_groups: 'Activity', show_activity_preview: 'Activity',
  mirror_activity_in_transcript: 'Activity', classify_main_messages: 'Activity', fold_main_messages: 'Activity',
  transcript_window: 'Scrolling', user_turn_anchor: 'Scrolling', execution_mode: 'Behaviour', live_reload: 'Behaviour',
  limits: 'Attachments', screen_display: 'Screen'};
// Settings written for one surface only ("chat.mobile.…", "chat.widget.…") belong under it.
const FIXED = /^chat\.(mobile|widget)\./;
const surfaceOf = setting => setting.params?.surface || setting.params?.layer || setting.id.match(FIXED)?.[1] || 'common';
const area = id => { const key = id.replace(FIXED, 'chat.').split('.')[1] || ''; return AREAS[key] || capital(words(key)); };
const button = (label, onClick) => {
  const element = node('button', 'ac-btn ac-btn-sm', label);
  element.type = 'button';
  element.style.webkitTapHighlightColor = 'transparent';
  element.addEventListener('click', event => { requestTouchVibration(event); onClick(element); });
  return element;
};

export function renderChatCustomization(stage, request, {agentId, canManage}) {
  const {body} = createSubpage(stage, {id: 'chat-customization', title: 'Server behaviour'});
  const page = 'agent:' + agentId;
  body.append(node('p', 'ac-hint', 'How chats with this agent look and behave. Values you change here apply to this '
    + 'agent only; everything else follows the app’s chat settings. Common is the shared default; Desktop, '
    + 'Mobile and Widget override it on those surfaces. Appearance rows paint the web chat: its message box, '
    + 'bubbles, header buttons, frame and embed widget.'));
  const status = node('p', 'ac-hint');
  status.setAttribute('role', 'status');
  const composerHost = node('div');
  const lookHost = node('div');
  const surfaceHost = node('div');
  const lists = node('div');
  const advanced = node('details', 'stp-unavailable');
  advanced.append(node('summary', 'ac-hint', 'Advanced: every chat value'));
  body.append(composerHost, lookHost, surfaceHost, status, lists, advanced);
  const store = createSettingsStore(request, page);
  let surface = 'common';
  const rows = new Map();

  // One described setting as a row, with the reset that drops this agent's own value.
  const addRow = (list, setting, title) => {
    const row = createSettingRow(list, {...setting, value: setting.value},
      {onSave: canManage ? store.save(setting) : undefined, title});
    if (!row) return;
    if (!canManage) row.setDisabled(true);
    rows.set(settingKey(setting), row.row);
    if (canManage && setting.source === 'agent') {
      row.row.querySelector('.ac-ability-label')?.append(button('Use app value', async element => {
        element.disabled = true;
        try { await store.reset(setting); draw(); } catch (error) { status.textContent = error.message; element.disabled = false; }
      }));
    }
  };

  const draw = () => {
    rows.clear();
    lists.replaceChildren();
    // The whole look applies to every surface, so it sits above the surface rows.
    lookHost.replaceChildren();
    for (const setting of store.settings.filter(s => s.id === 'web.look' && !s.unavailable)) {
      const list = createConfigList(lookHost, {label: 'Whole look'});
      addRow(list, setting, webSettingTitle(setting));
    }
    const chat = store.settings.filter(s => s.owner === CHAT && !s.unavailable && surfaceOf(s) === surface);
    const areas = new Map();
    for (const setting of chat) {
      const name = area(setting.id);
      if (!areas.has(name)) areas.set(name, []);
      areas.get(name).push(setting);
    }
    for (const [name, settings] of areas) {
      lists.append(node('div', 'ac-label stp-area', name));
      const list = createConfigList(lists, {label: name});
      for (const setting of settings) addRow(list, setting, settingTitle(setting, false));
    }
    // The web chat's own appearance, for this surface.
    const web = store.settings.filter(s => s.owner === WEB && s.id !== 'web.look' && !s.unavailable
      && (s.params?.layer || 'common') === surface);
    if (web.length) {
      lists.append(node('div', 'ac-label stp-area', 'Appearance'));
      const list = createConfigList(lists, {label: 'Appearance'});
      for (const setting of web) addRow(list, setting, webSettingTitle(setting));
      lists.append(node('p', 'ac-hint', 'A whole look is a starting point: appearance rows set here keep '
        + 'their own values until you reset them.'));
    }
    if (!chat.length && !web.length) lists.append(node('p', 'ac-hint', 'No chat settings are described for this surface yet.'));
  };
  const reload = async () => { await store.load(); draw(); };

  const surfaceRow = createSelectRow(createConfigList(surfaceHost, {label: 'Surface'}), {title: 'Surface',
    hint: 'Which chat these rows change.', options: SURFACES, value: surface,
    onSave: async value => { surface = value; draw(); }});
  surfaceRow.control.dataset.field = 'chat-surface';

  if (canManage) {
    createComposerBox(composerHost, {request, page, placeholder: 'e.g. "bigger message text and hide the header on phones"',
      onOpen: (id, params = {}) => {
        const chosen = params.layer || params.surface;
        if (chosen && chosen !== surface) { surface = chosen; surfaceRow.setValue(chosen); draw(); }
        const row = rows.get(settingKey({id, params})) || rows.get(id);
        if (row) highlight(row);
      },
      onApplied: reload});
    const resetAll = button('Reset all to app settings', async element => {
      if (!confirm('Remove all of this agent’s chat overrides? Its chats go back to the app’s settings.')) return;
      element.disabled = true;
      try {
        const overlay = await request('/agents/' + encodeURIComponent(agentId) + '/chat-config/chat');
        await request('/agents/' + encodeURIComponent(agentId) + '/chat-config/chat', 'DELETE',
          {expected_revision: overlay.revision});
        await reload();
        status.textContent = 'Chat settings reset to the app’s.';
      } catch (error) {
        status.textContent = error.message;
      } finally {
        element.disabled = false;
      }
    });
    body.append(resetAll);
  }
  advanced.addEventListener('toggle', () => { if (advanced.open && !advanced.dataset.drawn) void drawAdvanced(); });

  // Every scalar chat.json value, one lazily drawn section per top-level part.
  async function drawAdvanced() {
    advanced.dataset.drawn = '1';
    const path = '/agents/' + encodeURIComponent(agentId) + '/chat-config/chat';
    let doc;
    try { doc = await request(path); } catch (error) { advanced.append(node('p', 'ac-hint', error.message)); return; }
    let revision = doc.revision;
    const own = (pointer, overlay = doc.overlay) => pointer.split('/').slice(1)
      .reduce((value, key) => value && typeof value === 'object' ? value[key] : undefined, overlay) !== undefined;
    let queue = Promise.resolve();
    const patch = (pointer, value) => {
      const task = queue.then(async () => {
        const nested = pointer.split('/').slice(1).reverse().reduce((inner, key) => ({[key]: inner}), value);
        const saved = await request(path, 'PATCH', {patch: nested, expected_revision: revision});
        revision = saved.revision;
        doc.overlay = saved.overlay;
      });
      queue = task.catch(() => {});
      return task;
    };
    advanced.append(node('p', 'ac-hint', 'Raw values from chat.json, by their key names. Changes apply to this agent only.'));
    for (const [part, value] of Object.entries(doc.effective || {})) {
      if (!value || typeof value !== 'object' || Array.isArray(value)) continue;
      const section = node('details', 'stp-unavailable');
      section.append(node('summary', 'ac-hint', capital(words(part))));
      advanced.append(section);
      section.addEventListener('toggle', () => {
        if (!section.open || section.dataset.drawn) return;
        section.dataset.drawn = '1';
        createRawRows(createConfigList(section, {label: part}), value, '/' + part,
          {onSave: canManage ? patch : undefined, own, disabled: !canManage});
      });
    }
  }

  void reload().catch(error => { status.textContent = 'Chat settings unavailable: ' + error.message; });
}
