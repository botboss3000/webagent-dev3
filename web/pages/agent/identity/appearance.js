'use strict';

// Identity → Appearance: how chats with this agent look, edited as the agent's `web` overlay
// (GET / PATCH / DELETE /api/v3/agents/{id}/chat-config/web). One group per component (message
// box, bubbles, header, …); the "Applies to" choice picks the layer (Common, or Desktop /
// Mobile / Widget on top of it). Every key shows the app's value beside it, and whether this
// agent inherits it, sets it, or turned it to "none". Saves go one at a time with the revision
// the last one returned; the response carries the resolved document and contrast warnings. A 409
// (changed elsewhere) locks the rows until the page is reloaded; a 400's reason shows on the row.
// The row model is in ui-components/shared/appearance-rows/appearance-model.js.
import { createSubpage } from '../../../ui-components/shared/subpage-list/subpage-list.js';
import { createConfigList, createSelectRow } from '../../../ui-components/shared/config-rows/config-rows.js';
import { createAppearanceRow } from '../../../ui-components/shared/appearance-rows/appearance-rows.js';
import { COMPONENTS, LAYERS, collectLeaves, countOverrides, createRevisionQueue, getAt, patchFor, styleLeaves,
  styleNameProblem, titleOf } from '../../../ui-components/shared/appearance-rows/appearance-model.js';
import { requestTouchVibration } from '../../../ui-components/shared/vibrate/vibrate.js';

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
  element.addEventListener('click', event => { requestTouchVibration(event); onClick(element); });
  return element;
};
const groupTitle = group => group.map(titleOf).join(' › ');

export function renderAppearance(stage, request, {agentId, canManage}) {
  const {body} = createSubpage(stage, {id: 'chat-appearance', title: 'Appearance'});
  body.append(node('p', 'ac-hint', 'How chats with this agent look: colours, shapes and the widget. Each setting shows '
    + 'the app’s value; change it for this agent only, or use the app’s value again. Common applies everywhere; Desktop, '
    + 'Mobile and Widget change it on that screen only.'));
  if (!canManage) {
    body.append(node('p', 'ac-hint', 'Only people who manage this agent can change its appearance.'));
    return;
  }
  const path = '/agents/' + encodeURIComponent(agentId) + '/chat-config/web';
  const status = node('p', 'ac-hint');
  status.setAttribute('role', 'status');
  const banner = node('div', 'apr-banner');
  banner.hidden = true;
  banner.setAttribute('role', 'alert');
  const warnings = node('ul', 'apr-warnings');
  warnings.setAttribute('aria-label', 'Contrast warnings');
  const layerHost = node('div');
  const components = node('div', 'apr-components');
  const stylesHost = node('div');
  const actions = node('div', 'apr-actions');
  body.append(status, banner, layerHost, components, stylesHost, warnings, actions);

  let doc = null;
  let layer = 'common';
  let queue = null;
  const panels = new Map(); // component id → {details, body, count, rows: Map(leaf id → row)}

  const ctx = () => ({disabled: !queue || queue.locked, styles: styleNames()});
  const styleNames = () => [...new Set([...Object.keys(doc?.effective?.styles || {}), ...Object.keys(doc?.overlay?.styles || {})])].sort();

  const showWarnings = list => {
    warnings.replaceChildren(...(list || []).map(text => node('li', '', text)));
    warnings.hidden = !(list || []).length;
  };
  const lock = () => {
    banner.hidden = false;
    refreshAll();
  };

  // A save: the patch is built when its turn comes, from what the earlier saves returned.
  async function act(leaf, scope, action) {
    const full = leaf.fullPath || [...scope, ...leaf.path];
    const saved = await queue.enqueue(() => ({patch: patchFor(doc.overlay, full, action)}));
    return saved;
  }
  const afterSave = saved => {
    doc = saved;
    showWarnings(saved.warnings);
    refreshAll();
  };

  const layerTree = (kind, component) => doc?.[kind]?.components?.[component]?.[layer];
  const leavesOf = component => collectLeaves(layerTree('inherited', component) || {}, getAt(doc.overlay, [component, layer]),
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
        const row = createAppearanceRow(frame, leaf, ctx(), (changed, action) => act(changed, [component.id, layer], action).then(() => {}));
        panel.rows.set(leaf.id, row);
      }
    }
    panel.drawn = layer;
  }
  function refreshComponent(component) {
    const panel = panels.get(component.id);
    panel.details.hidden = !doc.effective?.components?.[component.id];
    panel.count.textContent = overrideText(countOverrides(doc.overlay, component.id));
    if (!panel.details.open) return;
    if (panel.drawn !== layer) { drawComponent(component); return; }
    const leaves = leavesOf(component.id);
    if (leaves.length !== panel.rows.size || leaves.some(leaf => !panel.rows.has(leaf.id))) { drawComponent(component); return; }
    for (const leaf of leaves) panel.rows.get(leaf.id).refresh(leaf, ctx());
  }
  const overrideText = count => (count ? count + (count === 1 ? ' change' : ' changes') : '');

  // ---- agent-defined styles: name + border, backdrop blur, radius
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
    const names = Object.keys(doc.overlay.styles || {}).sort();
    styleRows.clear();
    for (const name of names) {
      const head = node('div', 'apr-style-head');
      head.append(node('strong', '', name), button('Remove style', async element => {
        element.disabled = true;
        try { await queue.enqueue(() => ({patch: {styles: {[name]: null}}})); }
        catch (failure) { styleError.textContent = failure.message; element.disabled = false; }
      }));
      details.append(head);
      const frame = createConfigList(details, {label: name});
      for (const leaf of styleLeaves(name, doc.overlay.styles[name])) {
        styleRows.set(leaf.id, createAppearanceRow(frame, leaf, {...ctx(), unsetLabel: 'Unset', appLabel: 'Not set'},
          (changed, action) => act(changed, [], action).then(() => {})));
      }
    }
    const add = node('div', 'apr-add');
    const input = node('input', 'ac-input');
    input.type = 'text';
    input.placeholder = 'New style name, e.g. agent_glass';
    input.setAttribute('aria-label', 'New style name');
    input.maxLength = 40;
    const create = button('Add style', async element => {
      const name = input.value.trim();
      const problem = styleNameProblem(name, names);
      styleError.textContent = problem;
      if (problem) return;
      element.disabled = true;
      try {
        await queue.enqueue(() => ({patch: {styles: {[name]: {border: 'line'}}}}));
        input.value = '';
      } catch (failure) { styleError.textContent = failure.message; }
      element.disabled = ctx().disabled;
    });
    create.disabled = ctx().disabled;
    input.disabled = ctx().disabled;
    add.append(input, create);
    styleError = node('p', 'cfr-error');
    styleError.setAttribute('aria-live', 'polite');
    details.append(add, styleError);
    stylesHost.append(details);
  }
  let stylesOpen = false;
  let styleError = node('p');
  const styleRows = new Map();
  const styleCount = () => { const n = Object.keys(doc.overlay.styles || {}).length; return n ? n + (n === 1 ? ' style' : ' styles') : ''; };
  function refreshStyles() {
    const names = Object.keys(doc.overlay.styles || {}).sort();
    const expected = names.flatMap(name => styleLeaves(name, doc.overlay.styles[name]).map(leaf => leaf.id));
    if (!stylesHost.firstChild || expected.length !== styleRows.size || expected.some(id => !styleRows.has(id))) {
      drawStyles();
      return;
    }
    for (const name of names) {
      for (const leaf of styleLeaves(name, doc.overlay.styles[name])) {
        styleRows.get(leaf.id).refresh(leaf, {...ctx(), unsetLabel: 'Unset', appLabel: 'Not set'});
      }
    }
  }

  function refreshAll() {
    if (!doc) return;
    for (const component of COMPONENTS) if (panels.has(component.id)) refreshComponent(component);
    refreshStyles();
    resetButton.disabled = ctx().disabled;
  }

  // ---- reset all (two steps, no browser dialog)
  const resetButton = button('Reset all to app values…', () => {
    resetButton.hidden = true;
    confirmBar.hidden = false;
  }, 'ac-btn');
  const confirmBar = node('div', 'apr-add');
  confirmBar.hidden = true;
  const confirmText = node('span', 'ac-hint', 'Remove every appearance change for this agent?');
  const confirmReset = button('Yes, reset all', async element => {
    element.disabled = true;
    status.textContent = '';
    try {
      await queue.enqueue(() => ({}));
      status.textContent = 'Appearance reset to the app’s values.';
    } catch (failure) {
      status.textContent = failure.message;
    } finally {
      element.disabled = false;
      confirmBar.hidden = true;
      resetButton.hidden = false;
    }
  }, 'ac-btn ac-btn-danger');
  const cancelReset = button('Cancel', () => { confirmBar.hidden = true; resetButton.hidden = false; });
  confirmBar.append(confirmText, confirmReset, cancelReset);
  actions.append(resetButton, confirmBar);

  // ---- loading
  async function load() {
    status.textContent = '';
    doc = await request(path);
    if (queue) queue.reset(doc.revision);
    else {
      queue = createRevisionQueue({revision: doc.revision, onSaved: afterSave, onConflict: lock,
        send: ({expected_revision: revision, patch}) => (patch === undefined
          ? request(path, 'DELETE', {expected_revision: revision}) : request(path, 'PATCH', {patch, expected_revision: revision})),
        conflictMessage: 'This agent’s appearance was changed elsewhere. Reload to see the latest.'});
    }
    banner.hidden = true;
    showWarnings(doc.warnings);
    for (const panel of panels.values()) panel.drawn = null;
    refreshAll();
  }
  banner.append(node('span', '', 'This agent’s appearance was changed elsewhere (another tab or person). Reload to see the latest before editing.'),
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
    details.addEventListener('toggle', () => { if (details.open && doc) refreshComponent(component); });
  }

  void load().catch(failure => {
    status.textContent = failure.status === 404 ? 'You cannot change this agent’s appearance.' : 'Appearance unavailable: ' + failure.message;
    components.hidden = layerHost.hidden = actions.hidden = true;
  });
}
