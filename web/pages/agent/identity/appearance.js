'use strict';

// Identity → Chat configurator: how chats with this agent look, edited as the agent's `web` overlay
// (GET / PATCH /api/v3/agents/{id}/chat-config/web). One group per component (message box,
// bubbles, header, …); the "Applies to" choice picks the layer (Common, or Desktop / Mobile /
// Widget on top of it). Every key shows the app's value beside it, and whether this agent
// inherits it, sets it, or turned it to "none".
//
// Edits go to a draft held on this page: the save shelf (the Abilities page's Reset/Save bar)
// lists them, and Save sends them as one merge patch with the revision the page loaded. A 409
// (changed elsewhere) keeps the draft and offers Reload, which compares it with the latest.
// "Open chat" shows a sample conversation in the chat panel with the draft look (chat/preview);
// every edit redraws it. The row model is in components/appearance-rows/appearance-model.js.
import { createSubpage } from '../../../components/subpage-list/subpage-list.js';
import { createConfigList, createSelectRow } from '../../../components/config-rows/config-rows.js';
import { createAppearanceRow } from '../../../components/appearance-rows/appearance-rows.js';
import { COMPONENTS, LAYERS, collectLeaves, countOverrides, diffPaths, draftEffective, draftPatch, getAt, mergePatch,
  patchFor, setAt, styleLeaves, styleNameProblem, titleOf } from '../../../components/appearance-rows/appearance-model.js';
import { mountSaveShelf } from '../../../components/save-shelf/save-shelf.js';
import { AGENT_FILES, loadChatConfig } from '../../../components/chat-config/chat-config.js';
import { startAgentChat } from '../../../components/agent-chat/agent-chat.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';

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
const groupTitle = group => group.map(titleOf).join(' › ');
const SHELF_CSS = '/web/components/save-shelf/save-shelf.css';
// The chat file that owns each component (docs/web-chat-config.md).
const FILE_OF = {composer: 'chat-footer.json', controls: 'chat-footer.json', chips: 'chat-footer.json', header: 'chat-header.json',
  'bubble.user': 'chat-messages.json', 'bubble.agent': 'chat-messages.json', frame: 'chat-shell.json', theme: 'chat-shell.json',
  appearance: 'chat-shell.json', 'widget.window': 'chat-widget.json', 'widget.launcher': 'chat-widget.json'};
const phone = () => window.matchMedia('(max-width: 800px)').matches;

/** Save to JSON's hand-off: every value the draft sets, as the app file, JSON pointer and value
 *  to write there, for an agent to edit by hand and release through the broker. The app files
 *  take a bare null for "paint nothing"; the agent's own styles go into config/web/styles.json. */
export function saveToJsonPrompt(overlay) {
  const lines = diffPaths({}, overlay).map(path => {
    const value = getAt(overlay, path);
    const json = JSON.stringify(value && typeof value === 'object' && value.$none === true ? null : value);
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

export function renderAppearance(stage, request, {agentId, canManage}) {
  const {body} = createSubpage(stage, {id: 'chat-configurator', title: 'Chat configurator'});
  body.dataset.chatConfigurator = agentId;
  body.append(node('p', 'ac-hint', 'How chats with this agent look: colours, shapes and the widget. Open the chat to see a '
    + 'sample conversation with your changes as you make them; Save applies them to every chat. Common applies '
    + 'everywhere; Desktop, Mobile and Widget change it on that screen only.'));
  if (!canManage) {
    body.append(node('p', 'ac-hint', 'Only people who manage this agent can change its appearance.'));
    return;
  }
  if (!document.querySelector(`link[href="${SHELF_CSS}"]`)) document.head.append(Object.assign(node('link'), {rel: 'stylesheet', href: SHELF_CSS}));
  const path = '/agents/' + encodeURIComponent(agentId) + '/chat-config/web';
  const status = node('p', 'ac-hint');
  status.setAttribute('role', 'status');
  const banner = node('div', 'apr-banner');
  banner.hidden = true;
  banner.setAttribute('role', 'alert');
  const opens = node('div', 'apr-add apr-open');
  const warnings = node('ul', 'apr-warnings');
  warnings.setAttribute('aria-label', 'Contrast warnings');
  const layerHost = node('div');
  const components = node('div', 'apr-components');
  const stylesHost = node('div');
  const actions = node('div', 'apr-actions');
  body.append(opens, status, banner, layerHost, components, stylesHost, warnings, actions);

  let saved = null; // the server's document: overlay, inherited, effective, revision
  let draft = {}; // the overlay as edited on this page
  let effective = null; // draftEffective of the draft
  let layer = 'common';
  const panels = new Map(); // component id → {details, body, count, rows: Map(leaf id → row)}
  const view = () => ({overlay: draft, inherited: saved.inherited, effective});

  const ctx = () => ({disabled: !saved, styles: styleNames()});
  const styleNames = () => [...new Set([...Object.keys(effective?.styles || {}), ...Object.keys(draft.styles || {})])].sort();
  const showWarnings = list => {
    warnings.replaceChildren(...(list || []).map(text => node('li', '', text)));
    warnings.hidden = !(list || []).length;
  };

  // ---- the draft
  const labelOf = changePath => {
    const component = COMPONENTS.find(item => item.id === changePath[0]);
    if (changePath[0] === 'styles') return 'Style ' + changePath.slice(1).map(titleOf).join(' › ');
    const where = changePath[1] && changePath[1] !== 'common' ? ' (' + (LAYERS.find(([id]) => id === changePath[1])?.[1] || changePath[1]) + ')' : '';
    return (component?.title || changePath[0]) + where + ' › ' + changePath.slice(2).map(titleOf).join(' › ');
  };
  function changed() {
    effective = draftEffective(saved.inherited, draft, saved.effective);
    shelf.set({changes: diffPaths(saved.overlay, draft).map(changePath => ({
      label: labelOf(changePath),
      undo: async () => { setAt(draft, changePath, getAt(saved.overlay, changePath)); changed(); },
    }))});
    refreshAll();
    schedulePreview();
  }
  // A row action edits the draft only; the shelf saves.
  async function act(leaf, scope, action) {
    draft = mergePatch(draft, patchFor(draft, leaf.fullPath || [...scope, ...leaf.path], action));
    changed();
  }
  const shelf = mountSaveShelf(body, {
    leavePrompt: 'The chat configurator has unsaved changes. Leave it?',
    async onReset() { draft = structuredClone(saved.overlay); changed(); },
    async onSave() {
      try {
        const doc = await request(path, 'PATCH', {patch: draftPatch(saved.overlay, draft), expected_revision: saved.revision});
        saved = doc;
        draft = structuredClone(doc.overlay);
        showWarnings(doc.warnings);
        banner.hidden = true;
        changed();
        status.textContent = 'Saved for this agent.';
      } catch (failure) {
        if (failure.status === 409) { banner.hidden = false; throw Error('This agent’s look changed elsewhere: reload, then save again.'); }
        throw failure;
      }
    },
  });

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
      const preview = await import('../../../chat/preview/preview.js');
      if (preview.previewOpen() && savedFiles) await preview.updatePreview(docsNow());
      const widget = await import('../../../chat/preview/widget-preview.js');
      if (widget.widgetPreviewOpen() && savedFiles) await widget.openWidgetPreview({agentId, meta: meta(), docs: docsNow()});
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
        const {slidePage} = await import('../../../components/drawer-swipe/drawer-swipe.js');
        await new Promise(done => slidePage(document.getElementById('page-body'), 'right', () => {
          document.dispatchEvent(new CustomEvent('shell:chat'));
          done();
        }));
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

  // ---- component rows
  const layerTree = (kind, component) => view()[kind]?.components?.[component]?.[layer];
  const leavesOf = component => collectLeaves(layerTree('inherited', component) || {}, getAt(draft, [component, layer]),
    layerTree('effective', component) || {});

  function drawComponent(component) {
    const panel = panels.get(component.id);
    panel.body.replaceChildren();
    panel.rows.clear();
    const leaves = leavesOf(component.id);
    if (!leaves.length) panel.body.append(node('p', 'ac-hint', 'Nothing in this part can be changed for this agent.'));
    const groups = new Map();
    for (const leaf of leaves) {
      const name = groupTitle(leaf.group) || component.title;
      if (!groups.has(name)) groups.set(name, []);
      groups.get(name).push(leaf);
    }
    for (const [name, list] of groups) {
      panel.body.append(node('div', 'ac-label apr-group', name));
      const frame = createConfigList(panel.body, {label: name});
      for (const leaf of list) {
        panel.rows.set(leaf.id, createAppearanceRow(frame, leaf, ctx(), (changedLeaf, action) => act(changedLeaf, [component.id, layer], action)));
      }
    }
    panel.drawn = layer;
  }
  function refreshComponent(component) {
    const panel = panels.get(component.id);
    panel.details.hidden = !effective.components?.[component.id];
    panel.count.textContent = overrideText(countOverrides(draft, component.id));
    if (!panel.details.open) return;
    if (panel.drawn !== layer) { drawComponent(component); return; }
    const leaves = leavesOf(component.id);
    if (leaves.length !== panel.rows.size || leaves.some(leaf => !panel.rows.has(leaf.id))) { drawComponent(component); return; }
    for (const leaf of leaves) panel.rows.get(leaf.id).refresh(leaf, ctx());
  }
  const overrideText = count => (count ? count + (count === 1 ? ' change' : ' changes') : '');

  // ---- agent-defined styles: name + border, backdrop blur, radius
  let stylesOpen = false;
  let styleError = node('p');
  const styleRows = new Map();
  const styleCount = () => { const n = Object.keys(draft.styles || {}).length; return n ? n + (n === 1 ? ' style' : ' styles') : ''; };
  function drawStyles() {
    stylesHost.replaceChildren();
    const details = node('details', 'stp-unavailable apr-component');
    details.dataset.part = 'styles';
    details.open = stylesOpen;
    details.addEventListener('toggle', () => { stylesOpen = details.open; });
    const summary = node('summary', 'ac-hint');
    summary.append('Styles of your own ', node('span', 'apr-count', styleCount()));
    details.append(summary);
    details.append(node('p', 'ac-hint', 'A style is a recipe for a surface: its border, blur and corner radius. Define one here, '
      + 'then pick it as the Style of a message box, bubble or header button.'));
    const names = Object.keys(draft.styles || {}).sort();
    styleRows.clear();
    for (const name of names) {
      const head = node('div', 'apr-style-head');
      head.append(node('strong', '', name), button('Remove style', () => { setAt(draft, ['styles', name], undefined); changed(); }));
      details.append(head);
      const frame = createConfigList(details, {label: name});
      for (const leaf of styleLeaves(name, draft.styles[name])) {
        styleRows.set(leaf.id, createAppearanceRow(frame, leaf, {...ctx(), unsetLabel: 'Unset', appLabel: 'Not set'},
          (changedLeaf, action) => act(changedLeaf, [], action)));
      }
    }
    const add = node('div', 'apr-add');
    const input = node('input', 'ac-input');
    input.type = 'text';
    input.placeholder = 'New style name, e.g. agent_glass';
    input.setAttribute('aria-label', 'New style name');
    input.maxLength = 40;
    const create = button('Add style', () => {
      const name = input.value.trim();
      const problem = styleNameProblem(name, names);
      styleError.textContent = problem;
      if (problem) return;
      setAt(draft, ['styles', name], {border: 'line'});
      input.value = '';
      changed();
    });
    add.append(input, create);
    styleError = node('p', 'cfr-error');
    styleError.setAttribute('aria-live', 'polite');
    details.append(add, styleError);
    stylesHost.append(details);
  }
  function refreshStyles() {
    const names = Object.keys(draft.styles || {}).sort();
    const expected = names.flatMap(name => styleLeaves(name, draft.styles[name]).map(leaf => leaf.id));
    if (!stylesHost.firstChild || expected.length !== styleRows.size || expected.some(id => !styleRows.has(id))) {
      drawStyles();
      return;
    }
    for (const name of names) {
      for (const leaf of styleLeaves(name, draft.styles[name])) {
        styleRows.get(leaf.id).refresh(leaf, {...ctx(), unsetLabel: 'Unset', appLabel: 'Not set'});
      }
    }
  }

  function refreshAll() {
    if (!saved) return;
    for (const component of COMPONENTS) if (panels.has(component.id)) refreshComponent(component);
    refreshStyles();
  }

  // ---- every change back to the app's values, as a draft the shelf can still undo
  actions.append(button('Use the app’s values for everything', () => {
    draft = {};
    changed();
    status.textContent = 'Every change is back to the app’s value in the draft. Save to apply it.';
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
    const text = saveToJsonPrompt(draft);
    if (!diffPaths({}, draft).length) { jsonStatus.textContent = 'The draft sets nothing: there is nothing to write into the app files.'; return; }
    element.disabled = true;
    jsonStatus.textContent = 'Starting an agent chat…';
    try {
      const chat = await startAgentChat(request, text);
      jsonStatus.textContent = 'Sent to a new agent chat, which edits the files and releases them. ';
      jsonStatus.append(Object.assign(node('a', '', 'Open the chat'), {href: chat.url}));
      handoff.hidden = true;
    } catch (failure) {
      // The hand-off itself, to paste into an agent chat by hand.
      jsonStatus.textContent = 'Could not start the chat (' + failure.message + '). Copy this hand-off into an agent chat:';
      handoff.value = text;
      handoff.hidden = false;
    } finally {
      element.disabled = false;
    }
  }, 'ac-btn');
  const copyButton = button('Copy hand-off', async () => {
    handoff.value = saveToJsonPrompt(draft);
    handoff.hidden = false;
    try { await navigator.clipboard.writeText(handoff.value); jsonStatus.textContent = 'Hand-off copied: paste it into an agent chat.'; }
    catch { handoff.select(); jsonStatus.textContent = 'Select the hand-off below and copy it.'; }
  }, 'ac-btn');
  jsonHost.append(node('p', 'ac-hint', 'Save to JSON (administrators): make this look the app’s default for every agent by '
    + 'writing it into the app’s config files. An agent chat edits them and releases them; this agent’s own settings stay as they are.'),
    jsonButton, copyButton, jsonStatus, handoff);
  void request('/auth/me').then(me => { jsonHost.hidden = me?.is_admin !== true; }).catch(() => {});

  // ---- loading: a reload keeps the draft and compares it with the latest saved document
  async function load() {
    status.textContent = '';
    const keep = saved ? draft : null;
    saved = await request(path);
    draft = keep || structuredClone(saved.overlay);
    banner.hidden = true;
    showWarnings(saved.warnings);
    for (const panel of panels.values()) panel.drawn = null;
    changed();
  }
  banner.append(node('span', '', 'This agent’s look was changed elsewhere (another tab or person). Reload to compare your draft with the latest, then save again.'),
    button('Reload', async element => {
      element.disabled = true;
      try { await load(); } catch (failure) { status.textContent = 'Reload failed: ' + failure.message; } finally { element.disabled = false; }
    }));

  const layerRow = createSelectRow(createConfigList(layerHost, {label: 'Applies to'}), {title: 'Applies to',
    hint: 'Common applies to every screen. Desktop, Mobile and Widget change a setting on that screen only.',
    options: LAYERS, value: layer, onSave: async value => { layer = value; refreshAll(); }});
  layerRow.control.dataset.field = 'appearance-layer';

  for (const component of COMPONENTS) {
    const details = node('details', 'stp-unavailable apr-component');
    details.dataset.component = component.id;
    const summary = node('summary', 'ac-hint');
    const count = node('span', 'apr-count');
    summary.append(component.title + ' ', count);
    const panelBody = node('div');
    details.append(summary, node('p', 'ac-hint', component.hint), panelBody);
    components.append(details);
    panels.set(component.id, {details, body: panelBody, count, rows: new Map(), drawn: null});
    details.addEventListener('toggle', () => { if (details.open && saved) refreshComponent(component); });
  }

  void load().catch(failure => {
    status.textContent = failure.status === 404 ? 'You cannot change this agent’s appearance.' : 'Appearance unavailable: ' + failure.message;
    components.hidden = layerHost.hidden = actions.hidden = opens.hidden = true;
  });
}
