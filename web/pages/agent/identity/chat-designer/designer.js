'use strict';

// Identity → Chat designer: the agent's chat look, edited by clicking the chat itself. A sample
// chat (chat/preview, the real chat on a fixed conversation) sits beside a Theme panel; a click on
// any part of it (card, header and its buttons, bubbles, message box, field and buttons, chips,
// panels, the widget's launcher and window) opens a pop-up with every option that part has
// (designer-model.js lists them from the app files and the server's rules). On a phone the pop-up
// is the app's shared shelf (components/shelf) from the bottom edge: it slides up to open and down
// to close, and a swipe on its handle moves it between a low height (the sample stays
// in view above it) and a tall one, or closes. Above the sample, the chat style templates (the ones
// Identity → Profile offers, web/pages/new-agent/templates/) each replace the whole draft in one pick.
// Each pop-up starts with the part's templates: App look (none of this agent's own values), then
// each chat style template and each look in config/web/looks.json that paints it, cut to the part.
//
// Each option shows one row per value: Common (and the layouts that follow it) and, once a layout
// is ticked, that layout's own row. Every edit goes into a draft that redraws the sample; the save
// shelf sends the draft as one merge patch to the agent's `web` overlay (PATCH /agents/{id}/
// chat-config/web) with the revision the page loaded, and a 409 keeps the draft and offers Reload.

import { brand } from '../../../../shared-assets/brand/brand.js';
import {confirmDialog} from '../../../../components/confirm-dialog/confirm-dialog.js';
import {createSubpage} from '../../../../components/subpage-list/subpage-list.js';
import {boxText, diffPaths, draftEffective, draftPatch, getAt, isNone, isPair, pickerHex, redraft, setAt} from '../../../../components/appearance-rows/appearance-model.js';
import {mountSavePill} from '../../../../components/save-pill/save-pill.js';
import {levelRefusal} from '../../visitor-level.js';
import {createShelf} from '../../../../components/shelf/shelf.js';
import {AGENT_FILES, loadChatConfig} from '../../../../components/chat-config/chat-config.js';
import {requestTouchVibration} from '../../../../components/vibrate/vibrate.js';
import {draftFiles, lookOf} from '../appearance.js';
import {imageLibrary, imagePicker, imageThumb} from '../../../../components/image-picker/image-picker.js';
import {MAX_LAYERS} from '../../../../chat/widget/launcher-look.js';
import {ART_FIELDS, COLOUR_TONES, PARTS, PROFILES, PROFILE_TITLES, colourChoice, freeValue, parseList, parseRadius, parseSpaces, partOf, partOptions,
  resetRow, rowsOf, partAt, setRowValue, themeOptions, tick, titleOf, partTemplates, templateOf, applyTemplate,
  clearPart, chatTemplateOf, asPartSources, STAGES, LAYOUT_IDS, CONTROL_TITLES, HEADER_KEPT, ZONE_TITLES, layoutCells, cellPath, layoutLayer,
  placeControl, removeControl, shiftControl, writeLayout, zoneSettingPath} from './designer-model.js';
import {createContentBoard} from './content-board.js';
import {createAsk} from './designer-ask.js';
import {matchRequest} from './designer-matcher.js';
import {csrf} from '../../../../shell/api.js';
import {dropArrangement, lookOnly, pickStyle, whoHas, withArrange, withWidgetLayout} from './arrangement.js';
import {LAYOUT_SAVED} from '../widget-layout.js';

const CSS = new URL('./designer.css', import.meta.url).href;
const PILL_CSS = '/web/components/save-pill/save-pill.css';
// The app's shared slide-in shelf, which slides the phone sheet up and away.
const SLIDE_CSS = '/web/components/shelf/shelf.css';
const WINDOW_CSS = new URL('../../../../chat/widget/window.css', import.meta.url).href;
const VIEWS = [['desktop', 'Desktop'], ['mobile', 'Phone'], ['widget', 'Widget']];
const COMPONENT_TITLES = {frame: 'Chat card', theme: 'Theme', appearance: 'Appearance', header: 'Header', 'bubble.user': 'Your messages',
  'bubble.agent': 'Agent messages', composer: 'Message box', controls: 'Message box controls', chips: 'Chips',
  'widget.window': 'Widget window', 'widget.launcher': 'Widget launcher', styles: 'Style'};
// The parts the drop-down over the sample offers, for keyboards and for parts that are hard to hit.
const PART_LIST = [['frame', ''], ['header', ''], ['header-control', 'session-title'], ['bubble-agent', ''], ['bubble-user', ''],
  ['panels', ''], ['chips', ''], ['composer', ''], ['field', ''], ['composer-control', 'send'], ['launcher', ''], ['window', '']];
const sheet = () => window.matchMedia('(max-width: 800px)').matches;
// The footer and the header have two modes: Design (their look) and Content (which control sits where).
const LAYOUT_PARTS = new Set(['composer', 'header']);
const BAR_NAMES = {composer: 'footer', header: 'header'};
const componentOf = part => (part === 'header' ? 'header' : 'composer');
// The part that sets one control's look: the message field and the progress note have their own.
const controlPart = (component, id) => (component === 'header' ? {part: 'header-control', sub: id}
  : id === 'input' ? {part: 'field', sub: 'input'} : id === 'progress' || id === 'run-activity' ? {part: 'chips', sub: ''} : {part: 'composer-control', sub: id});
// Shorter names for the grid's narrow cells.
const SHORT_NAMES = {input: 'Field', 'chat-options': 'Options', 'chat-configurator': 'Designer'};
const STAGE_HINTS = {idle: 'Shows while the field is empty and not in use (the sample shows this one).',
  compact: 'Shows while the field is in use and its text fits on one line.', primary: 'Shows once the text needs more than one line.'};


const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};
const button = (label, onClick, className = 'btn btn-sm') => {
  const element = node('button', className, label);
  element.type = 'button';
  element.style.webkitTapHighlightColor = 'transparent';
  element.addEventListener('click', event => { requestTouchVibration(event); onClick(element, event); });
  return element;
};
const linkCss = href => { if (!document.querySelector(`link[href="${href}"]`)) document.head.append(Object.assign(node('link'), {rel: 'stylesheet', href})); };
const describe = value => {
  if (value === undefined || value === null) return 'not set';
  if (isNone(value)) return 'none';
  if (typeof value === 'object') return JSON.stringify(value);
  return String(value);
};

export function renderChatDesigner(stage, request, {agentId, canManage, levels = null, identity = () => null, designer = null}) {
  const {body} = createSubpage(stage, {id: 'chat-designer', title: 'Chat designer'});
  body.dataset.chatDesigner = agentId;
  body.append(node('p', 'ac-hint', 'Click any part of the sample chat to change how it looks. The Theme sets the look every part '
    + 'starts from. Each option starts as one Common value; tick Desktop, Mobile or Widget to give that layout its own.'));
  if (!canManage) { body.append(node('p', 'ac-hint', 'Only people who manage this agent can change its chats.')); return; }
  linkCss(CSS);
  linkCss(PILL_CSS);
  linkCss(WINDOW_CSS);
  const controlsPath = '/agents/' + encodeURIComponent(agentId) + '/chat-config/controls';
  const webPath = '/agents/' + encodeURIComponent(agentId) + '/chat-config/web';
  const library = imageLibrary(request, agentId);

  const status = node('p', 'ac-hint cd-status');
  status.setAttribute('role', 'status');
  const banner = node('div', 'cd-banner');
  banner.hidden = true;
  banner.setAttribute('role', 'alert');
  banner.append(node('span', '', 'This agent’s chat look was changed elsewhere. Reload to see it; your edits stay in the draft.'),
    button('Reload', () => load()));
  const warnings = node('ul', 'cd-warnings');
  warnings.setAttribute('aria-label', 'Contrast warnings');
  warnings.hidden = true;
  const layout = node('div', 'cd-layout');
  const themePanel = node('aside', 'cd-theme');
  themePanel.setAttribute('aria-label', 'Theme');
  const preview = node('section', 'cd-preview');
  preview.setAttribute('aria-label', 'Sample chat');
  layout.append(preview, themePanel);
  // The whole-chat templates (the ones Identity → Profile offers): one pick replaces the draft.
  const templateBar = node('section', 'cd-chat-templates');
  templateBar.setAttribute('aria-label', 'Chat style template');
  // The ready-made control setups, beside the styles: which controls there are and who has them.
  const setupBar = node('section', 'cd-chat-templates cd-setups');
  setupBar.setAttribute('aria-label', 'Controls setup');
  setupBar.hidden = true;
  body.append(banner, status, templateBar, setupBar, layout, warnings);

  let web = null; // the saved document: overlay, inherited, effective, revision
  let draft = {}; // the overlay as edited here
  let catalogue = null; // config/web/chat-controls.json
  let rights = null; // the saved `controls` document
  let rightsDraft = {}; // its overlay as edited here: {setup, who}
  let mode = 'design';
  const ladder = levels?.order?.length ? levels.order : ['operator', 'member', 'visitor'];
  let level = ladder[0];
  const setupOf = () => rightsDraft.setup || rights?.base || 'standard';
  // The app's values with the chosen setup's own arrangement under the agent's.
  const settle = () => { web.inherited = withArrange(web.app, catalogue?.setups?.[setupOf()]?.arrange); };
  let effective = null; // the draft resolved over the app's values
  let looks = [];
  let chatTemplates = []; // web/pages/new-agent/templates: {id, name, description, overlay}
  let startedFrom = ''; // the template the draft was last set from, for the Custom note
  // Every key a template or a look sets is an option, so a part can be built to any of them.
  const extras = () => [...chatTemplates.map(template => template.overlay), ...looks.map(look => look.patch)];
  let view = sheet() ? 'mobile' : 'desktop';
  const memory = new Map(); // option id → the layout rows the person split (designer-model.rowsOf)

  // ---- the draft
  const titled = path => {
    if (path[0] === 'styles') return 'Style ' + path.slice(1).map(titleOf).join(' › ');
    const [component, layer, ...rest] = path;
    return (COMPONENT_TITLES[component] || titleOf(component)) + ' › ' + rest.map(titleOf).join(' › ') + ' (' + (PROFILE_TITLES[layer] || layer) + ')';
  };
  function changed({redraw = true} = {}) {
    settle();
    effective = draftEffective(web.inherited, draft, web.effective);
    const rightsChanges = rights ? diffPaths(rights.overlay, rightsDraft).map(path => ({label: rightsLabel(path),
      undo: async () => { setAt(rightsDraft, path, getAt(rights.overlay, path)); changed(); }})) : [];
    pill.set({changes: [...rightsChanges, ...diffPaths(web.overlay, draft).map(path => ({label: titled(path),
      undo: async () => { setAt(draft, path, getAt(web.overlay, path)); memory.clear(); changed(); }}))]});
    drawTemplates();
    drawSetups();
    if (mode === 'content') content.draw();
    if (redraw) { drawTheme(); popover.refresh(); } else popover.marks();
    popover.settle();
    schedulePreview();
  }
  const pill = mountSavePill(body, {
    leavePrompt: 'The chat designer has unsaved changes. Leave it?',
    async onReset() { draft = structuredClone(web.overlay); rightsDraft = structuredClone(rights?.overlay || {}); memory.clear(); changed(); },
    async onSave() {
      try {
        if (rights && diffPaths(rights.overlay, rightsDraft).length) {
          const saved = await request(controlsPath, 'PATCH', {patch: draftPatch(rights.overlay, rightsDraft), expected_revision: rights.revision});
          rights = {...rights, overlay: saved.overlay || {}, revision: saved.revision};
          rightsDraft = structuredClone(rights.overlay);
        }
        if (diffPaths(web.overlay, draft).length) {
          web = await request(webPath, 'PATCH', {patch: draftPatch(web.overlay, draft), expected_revision: web.revision});
          web.app = web.inherited;
        }
        draft = structuredClone(web.overlay);
        banner.hidden = true;
        showWarnings(web.warnings);
        changed();
        status.textContent = 'Saved for this agent.';
      } catch (failure) {
        if (failure.status === 409) { banner.hidden = false; throw Error('This agent’s chat look changed elsewhere: reload, then save again.'); }
        throw failure;
      }
    },
  });
  // The Ask tab: requests to the app's Designer agent, laid over this draft (designer-ask.js).
  const ask = createAsk({request, agentId, parts: PARTS,
    draft: () => draft,
    setDraft(next) { draft = next; memory.clear(); changed(); },
    files(overlay) {
      const resolved = draftEffective(web.inherited, overlay, web.effective);
      return Object.fromEntries(PROFILES.map(profile => [profile, draftFiles(savedFiles?.[profile] || {}, resolved, overlay, profile)]));
    },
    titled,
    controlName: id => CONTROL_TITLES[id] || titleOf(id),
    onLock() { markBusy(); popover.refresh(); },
    onChange() { popover.refresh(); },
    alive: () => body.isConnected,
    csrf,
    unlockSeconds: () => askInfo?.unlock_seconds,
    about: (part, sub) => askAbout(part, sub),
    // The settings matcher reads the same options Options shows, valued as the sample shows them (Common layer).
    match: (part, sub, text) => matchRequest(text, {part, sub, groups: partOptions(part, web.inherited, sub, extras()),
      now: option => getAt(effective?.components?.[option.component]?.common || {}, option.path)}),
    designer: () => askInfo?.available === true,
  });
  // GET /designer: {available, matcher, unlock_seconds}. The Ask tab shows when either the Designer takes requests or
  // the page's matcher may run (every signed-in non-guest); without both there is no Ask tab.
  let askInfo = null;
  Promise.resolve(designer).then(info => { askInfo = info?.available || info?.matcher ? info : null; if (askInfo) popover.refresh(); }, () => {});
  // What the Designer is told about the clicked element, from the draft on screen (design decision 13).
  const leaves = (tree, keep, path = [], out = {}) => {
    for (const [key, value] of Object.entries(tree && typeof tree === 'object' && !Array.isArray(tree) ? tree : {})) {
      const here = [...path, key];
      if (value && typeof value === 'object' && !Array.isArray(value)) leaves(value, keep, here, out);
      else if (keep.test(here.join('.')) && Object.keys(out).length < 30) out[here.join('.')] = value;
    }
    return out;
  };
  function askAbout(part, sub) {
    const look = effective?.components || {};
    const options = partOptions(part, web.inherited, sub, extras()).flatMap(group => group.options)
      .filter(option => option.spec?.kind !== 'slots' || LAYOUT_PARTS.has(part))
      .map(option => {
        const value = layer => getAt(look[option.component]?.[layer] || {}, option.path);
        const now = {common: value('common')};
        for (const layer of PROFILES) if (JSON.stringify(value(layer)) !== JSON.stringify(now.common)) now[layer] = value(layer);
        return {id: option.id, allowed: option.spec, now};
      });
    return {
      element: PARTS[part]?.take?.[0]?.[0] || part,
      title: PARTS[part]?.title || part,
      button: sub ? CONTROL_TITLES[sub] || titleOf(sub) : '',
      options,
      theme: leaves(look.theme?.common, /colou?r|font|border|radius|corner|accent/),
      container: part === 'frame' ? {} : leaves(look.frame?.common, /fill|colou?r|padding|gap|spacing|margin/),
      others: Object.entries(PARTS).filter(([id]) => id !== part).map(([, item]) => item.title),
    };
  }
  // The element the Designer works on wears its busy mark in the sample, also after a redraw.
  function markBusy() {
    for (const item of host.querySelectorAll('[data-designer-busy]')) item.removeAttribute('data-designer-busy');
    const busy = ask.busyPart();
    const element = busy && elementOf(busy.part, busy.sub);
    if (element) element.setAttribute('data-designer-busy', 'Designer is working');
  }
  const showWarnings = list => {
    warnings.replaceChildren(...(list || []).map(text => node('li', '', text)));
    warnings.hidden = !(list || []).length;
  };

  // ---- one option: its rows, each with a control and the layout ticks
  function optionBlock(option, {compact = false} = {}) {
    const element = node('div', 'cd-option');
    element.dataset.option = option.id;
    if (['slots', 'image', 'art'].includes(option.spec.kind)) element.classList.add('is-wide');
    const rerender = () => element.replaceWith(optionBlock(option, {compact}));
    const rows = rowsOf(option, draft, effective, memory);
    const head = node('div', 'cd-option-head');
    const title = node('span', 'cd-option-title', option.title);
    head.append(title);
    if (rows.some(row => row.own)) head.append(Object.assign(node('span', 'cd-dot'), {title: 'Changed for this agent'}));
    if (option.commonOnly) head.append(node('span', 'cd-same', 'Same on every layout'));
    element.append(head);
    rows.forEach((row, index) => {
      const line = node('div', 'cd-row');
      line.dataset.rowKind = row.kind;
      const valueBox = node('div', 'cd-row-value');
      if (rows.length > 1) {
        valueBox.append(node('span', 'cd-row-label', row.kind === 'common'
          ? 'Common' + (row.layers.length ? ' · ' + row.layers.map(layer => PROFILE_TITLES[layer]).join(', ') : ' · no layout uses it now')
          : row.layers.map(layer => PROFILE_TITLES[layer]).join(', ')));
      }
      const commit = value => { setRowValue(option, row, value, draft); changed({redraw: false}); rerender(); drawThemeLater(); };
      const live = value => { setRowValue(option, row, value, draft); changed({redraw: false}); };
      const control = node('div', 'cd-control');
      control.append(...controlFor(option, row, commit, live));
      if (row.own) {
        const reset = button('↺', () => { resetRow(option, row, draft); changed({redraw: false}); rerender(); }, 'cd-reset');
        reset.title = 'Use the app’s value';
        reset.setAttribute('aria-label', 'Use the app’s value for ' + option.title);
        control.append(reset);
      } else control.append(Object.assign(node('span', 'cd-app', 'App'), {title: 'The app’s value: ' + describe(row.value)}));
      valueBox.append(control);
      line.append(valueBox);
      if (!option.commonOnly) line.append(ticksFor(option, rows, index, rerender));
      element.append(line);
    });
    return element;
  }
  function ticksFor(option, rows, index, rerender) {
    const row = rows[index];
    const box = node('div', 'cd-ticks');
    for (const layer of ['common', ...PROFILES]) {
      const label = node('label', 'cd-tick');
      const input = node('input');
      input.type = 'checkbox';
      input.checked = layer === 'common' ? row.kind === 'common' : row.kind === 'split' && row.layers.includes(layer);
      input.disabled = layer === 'common' && row.kind === 'common';
      input.dataset.layer = layer;
      input.setAttribute('aria-label', PROFILE_TITLES[layer] + (layer === 'common' ? '' : ' only') + ': ' + option.title);
      input.title = layer === 'common' ? (row.kind === 'common' ? 'This row is the Common value' : 'Use this value on every layout')
        : PROFILE_TITLES[layer] + ' only';
      input.addEventListener('click', event => requestTouchVibration(event));
      input.addEventListener('change', () => {
        memory.set(option.id, tick(option, rows, index, layer, input.checked, draft, effective));
        changed({redraw: false});
        rerender();
        drawThemeLater();
      });
      label.append(input, node('span', 'cd-tick-mark'));
      box.append(label);
    }
    return box;
  }

  // ---- the control for one value
  function controlFor(option, row, commit, live) {
    const {spec} = option;
    const value = row.value;
    const name = option.title + (row.kind === 'split' ? ' (' + row.layers.map(layer => PROFILE_TITLES[layer]).join(', ') + ')' : '');
    const named = element => { element.setAttribute('aria-label', name); return element; };
    const problem = node('span', 'cd-problem');
    problem.setAttribute('role', 'alert');
    const guarded = parse => text => {
      problem.textContent = '';
      try { commit(parse(text)); } catch (failure) { problem.textContent = failure.message; }
    };
    const select = (options, current, onChange) => {
      const element = named(node('select', 'ac-input ac-input-sm cd-select'));
      for (const [key, label] of options) element.append(Object.assign(node('option', '', label), {value: key}));
      if (![...element.options].some(item => item.value === current)) element.append(Object.assign(node('option', '', current), {value: current}));
      element.value = current;
      element.addEventListener('change', () => onChange(element.value));
      return element;
    };
    const unset = [['', 'Not set']];
    const noneOption = option.noneAllowed ? [['$none', 'None']] : [];
    const fromWord = word => (word === '' ? undefined : word === '$none' ? {$none: true} : word);
    const wordOf = current => (current === undefined || current === null ? '' : isNone(current) ? '$none' : String(current));
    switch (spec.kind) {
      case 'number': {
        if (isNone(value)) return [select([...unset, ['$none', 'None'], ['set', 'Set a value']], '$none', next => commit(next === 'set' ? spec.min : fromWord(next)))];
        const range = named(node('input', 'cd-range'));
        Object.assign(range, {type: 'range', min: spec.min, max: spec.max, step: spec.step});
        range.value = typeof value === 'number' ? value : spec.min;
        if (typeof value !== 'number') range.classList.add('is-unset');
        const field = node('input', 'ac-input ac-input-sm cd-number');
        Object.assign(field, {type: 'number', min: spec.min, max: spec.max, step: spec.step, value: typeof value === 'number' ? value : '', placeholder: '–'});
        field.setAttribute('aria-label', name + ' value');
        range.addEventListener('input', () => { field.value = range.value; range.classList.remove('is-unset'); live(Number(range.value)); });
        range.addEventListener('change', () => commit(Number(range.value)));
        field.addEventListener('change', () => commit(field.value === '' ? undefined : Math.min(spec.max, Math.max(spec.min, Number(field.value)))));
        const out = [range, field];
        if (spec.unit) out.push(node('span', 'cd-unit', spec.unit));
        return out;
      }
      case 'select': return [select([...unset, ...noneOption, ...spec.options], wordOf(value), next => commit(fromWord(next)))];
      case 'style': {
        const names = Object.keys(effective?.styles || {}).sort();
        return [select([...unset, ...noneOption, ...names.map(item => [item, titleOf(item)])], wordOf(value), next => commit(fromWord(next)))];
      }
      case 'toggle': {
        const label = node('label', 'conn-toggle-wrap');
        const input = named(node('input', 'conn-toggle'));
        input.type = 'checkbox';
        input.checked = value === true;
        input.addEventListener('change', () => commit(input.checked));
        label.append(input, Object.assign(node('span', 'conn-toggle-track'), {ariaHidden: 'true'}));
        return [label];
      }
      case 'colour': {
        const choice = colourChoice(value);
        const words = [...COLOUR_TONES.map(tone => [tone, titleOf(tone)]), ...(spec.words || []).map(word => [word, titleOf(word)])];
        const current = choice.mode === 'pair' ? 'custom' : choice.mode === 'none' ? '$none' : choice.mode === 'word' ? choice.word : '';
        const out = [select([...unset, ...noneOption, ...words, ['custom', 'Custom colour…']], current, next => {
          if (next !== 'custom') { commit(fromWord(next)); return; }
          commit({light: '#ffffff', dark: '#1f1f1f'});
        })];
        if (choice.mode === 'pair') {
          for (const side of ['light', 'dark']) {
            const swatch = node('input', 'cd-swatch');
            swatch.type = 'color';
            swatch.value = pickerHex(choice[side]) || (side === 'light' ? '#ffffff' : '#1f1f1f');
            swatch.title = (side === 'light' ? 'Light' : 'Dark') + ' theme colour';
            swatch.setAttribute('aria-label', name + ': ' + side + ' theme colour');
            swatch.addEventListener('input', () => live({...{light: choice.light, dark: choice.dark}, [side]: swatch.value}));
            swatch.addEventListener('change', () => commit({light: choice.light, dark: choice.dark, [side]: swatch.value}));
            out.push(swatch);
          }
        }
        return out;
      }
      case 'radius': {
        const field = named(node('input', 'ac-input ac-input-sm cd-text'));
        Object.assign(field, {value: Array.isArray(value) ? value.join(' ') : value ?? '', placeholder: '12, pill or 4 corners'});
        field.addEventListener('change', () => (field.value.trim() === '' ? commit(undefined) : guarded(parseRadius)(field.value)));
        return [field, problem];
      }
      case 'box': {
        const field = named(node('input', 'ac-input ac-input-sm cd-text'));
        Object.assign(field, {value: boxText(value), placeholder: spec.placeholder || '8 or 0 8 8 8'});
        field.addEventListener('change', () => (field.value.trim() === '' ? commit(undefined)
          : guarded(text => parseSpaces(text, spec))(field.value)));
        return [field, problem];
      }
      case 'slots': return [slotGrid(option, value, commit, name)];
      case 'image': return [imageControl(option, row, commit, name)];
      case 'art': return [artControl(option, row, commit, live, name)];
      case 'json': case 'readonly': {
        if (Array.isArray(value) && value.every(item => typeof item === 'string') && spec.kind === 'readonly') {
          const field = named(node('input', 'ac-input ac-input-sm cd-text'));
          Object.assign(field, {value: value.join(', '), placeholder: 'a, b, c'});
          field.addEventListener('change', () => commit(parseList(field.value)));
          return [field];
        }
        const area = named(node('textarea', 'ac-input ac-input-sm cd-json'));
        area.rows = 3;
        area.value = value === undefined || value === null ? '' : JSON.stringify(value);
        if (spec.hint) area.placeholder = spec.hint;
        area.addEventListener('change', () => (area.value.trim() === '' ? commit(undefined) : guarded(JSON.parse)(area.value)));
        return [area, problem];
      }
      default: {
        const field = named(node('input', 'ac-input ac-input-sm cd-text'));
        field.value = value === undefined || value === null || isNone(value) ? '' : String(value);
        field.placeholder = isNone(value) ? 'none' : 'Not set';
        field.addEventListener('change', () => commit(field.value.trim() === '' ? undefined : spec.free ? freeValue(field.value) : field.value));
        return [field];
      }
    }
  }

  // ---- a background image: what the part shows now, and the agent's images to pick from.
  function imageControl(option, row, commit, name, choose) {
    // With no image left, a value that would show from below (the app's, or Common's) is turned off.
    const below = !option.component ? undefined : (row.kind === 'split' ? getAt(draft, [option.component, 'common', ...option.path]) : undefined)
      ?? getAt(web.inherited, ['components', option.component, row.kind === 'split' ? row.layers[0] : 'common', ...option.path]);
    const nothing = below && !isNone(below) ? {$none: true} : undefined;
    return imagePicker({library, value: row.value, name, choose, themes: true, onPick: value => commit(value || nothing),
      used: src => JSON.stringify(draft).includes(src),
      // The picture it makes joins the agent's images, so they are read again when next opened.
      make: () => (askInfo?.available === true ? () => { library.images = null; popover.showAsk('For “' + (name === 'Image' ? 'Background image' : name) + '”: ', {picture: true}); } : null)});
  }

  // ---- the pictures the widget's button is drawn from, the first at the back: each with its picture, its
  // place and its movements (designer-model.js ART_FIELDS), opened one at a time.
  let artOpen = -1;
  function artControl(option, row, commit, live, name) {
    // The pictures as edited so far: a field redraws its own line only, so typing in the next one is never cut off.
    let layers = Array.isArray(row.value) ? row.value : [];
    const wrap = node('div', 'cd-art');
    const put = (next, open = artOpen) => { artOpen = open; commit(next.length ? next : Array.isArray(getAt(web.inherited, ['components', option.component, 'common', ...option.path])) ? undefined : []); };
    const small = (label, text, onPress, off = false) => {
      const item = button(label, onPress, 'btn btn-sm');
      item.setAttribute('aria-label', text);
      item.disabled = off;
      return item;
    };
    layers.forEach((shown, index) => {
      const box = node('details', 'cd-art-layer');
      box.dataset.layer = index;
      box.open = artOpen === index;
      const called = 'Picture ' + (index + 1);
      const src = isPair(shown.src) ? shown.src[document.body.classList.contains('light-mode') ? 'light' : 'dark'] : shown.src;
      const summary = node('summary', 'cd-art-head');
      summary.append(imageThumb(src), node('span', 'cd-art-name', called + (index === 0 && layers.length > 1 ? ' (back)' : index && index === layers.length - 1 ? ' (front)' : '')));
      box.append(summary);
      const swapped = to => { const next = [...layers]; [next[index], next[to]] = [next[to], next[index]]; return next; };
      const tools = node('div', 'cd-art-tools');
      tools.append(small('‹ Back', 'Move ' + called + ' further back', () => put(swapped(index - 1), index - 1), index === 0),
        small('Front ›', 'Move ' + called + ' further to the front', () => put(swapped(index + 1), index + 1), index === layers.length - 1),
        small('Copy', 'Copy ' + called, () => put(layers.toSpliced(index + 1, 0, structuredClone(layers[index])), index + 1), layers.length >= MAX_LAYERS),
        small('Remove', 'Remove ' + called, () => put(layers.toSpliced(index, 1), -1)));
      const draw = () => {
        if (box.dataset.drawn) return;
        box.dataset.drawn = '1';
        for (const field of ART_FIELDS) {
          const edited = value => {
            const next = structuredClone(layers[index]);
            setAt(next, field.path, value);
            if (next.near && !Object.keys(next.near).length) delete next.near;
            return next.src ? layers.with(index, next) : layers.toSpliced(index, 1);
          };
          const line = node('div', 'cd-art-field' + (field.spec.kind === 'image' ? ' is-picture' : ''));
          line.dataset.field = field.path.join('.');
          const control = node('div', 'cd-control');
          const keep = value => { layers = edited(value); live(layers); };
          const fill = () => control.replaceChildren(...controlFor({title: name + ', ' + called.toLowerCase() + ': ' + field.title, spec: field.spec},
            {kind: 'common', layers: [], value: getAt(layers[index], field.path) ?? field.app},
            field.spec.kind === 'image' ? value => put(edited(value)) : value => { keep(value); fill(); }, keep));
          fill();
          line.append(node('span', 'cd-art-label', field.title), control);
          box.append(line);
        }
        box.append(tools);
      };
      if (box.open) draw();
      box.addEventListener('toggle', () => { if (box.open) { artOpen = index; draw(); } else if (artOpen === index && box.isConnected) artOpen = -1; });
      wrap.append(box);
    });
    const actions = node('div', 'cd-art-tools');
    if (layers.length < MAX_LAYERS) {
      const add = node('div', 'cd-art-add');
      add.append(imageControl({}, {kind: 'common', layers: [], value: undefined}, src => { if (src) put([...layers, {src}], layers.length); }, 'New picture', 'Add a picture…'));
      wrap.append(add);
    }
    const play = button('Show how it reacts to a message', () => tryMessage(), 'btn btn-sm');
    play.dataset.tryMessage = '';
    actions.append(play);
    wrap.append(actions);
    if (!layers.length) wrap.prepend(node('p', 'ac-hint', 'Draw the button from up to ' + MAX_LAYERS + ' pictures laid over each other instead of its icon. Each can move by itself, follow the pointer and react to a new message. The templates above show ready-made ones.'));
    return wrap;
  }

  // ---- which control sits in which row and cell: three rows of Left, Centre and Right, each a
  // comma list of control ids. The header keeps a list of rows, the message box numbered rows.
  const HEADER_IDS = ['agent-name', 'agent-avatar', 'session-title', 'session-shelf', 'share', 'request-help', 'people', 'sidebar', 'window-grip', 'window-minimize',
    'window-close', 'window-dock'];
  const COMPOSER_IDS = ['input', 'send', 'stop', 'attach', 'mic', 'mode', 'models', 'chat-options', 'run-activity', 'progress'];
  function slotGrid(option, value, commit, name) {
    const list = option.component === 'header';
    const rowAt = index => (list ? (Array.isArray(value) ? value[index] : undefined) : value?.[String(index + 1)]) || {};
    const grid = node('div', 'cd-slots');
    grid.setAttribute('role', 'group');
    grid.setAttribute('aria-label', name);
    grid.append(node('span', 'cd-slots-corner'), ...['Left', 'Centre', 'Right'].map(text => node('span', 'cd-slots-head', text)));
    const fields = [];
    const ids = list ? HEADER_IDS : COMPOSER_IDS;
    const datalist = node('datalist');
    datalist.id = 'cd-slot-ids-' + option.component;
    for (const id of ids) datalist.append(Object.assign(node('option'), {value: id}));
    const send = () => {
      const rows = [0, 1, 2].map(index => {
        const keep = rowAt(index);
        const row = list && keep.surface !== undefined ? {surface: keep.surface} : {};
        for (const [cell, field] of fields[index]) row[cell] = parseList(field.value);
        return row;
      });
      commit(list ? rows : Object.fromEntries(rows.map((row, index) => [String(index + 1), row])));
    };
    for (const index of [0, 1, 2]) {
      grid.append(node('span', 'cd-slots-row', 'Row ' + (index + 1)));
      const cells = [];
      for (const cell of ['left', 'center', 'right']) {
        const field = node('input', 'ac-input ac-input-sm cd-slot');
        Object.assign(field, {value: (rowAt(index)[cell] || []).join(', '), placeholder: '–'});
        field.setAttribute('list', datalist.id);
        field.setAttribute('aria-label', name + ': row ' + (index + 1) + ', ' + (cell === 'center' ? 'centre' : cell));
        field.addEventListener('change', send);
        cells.push([cell, field]);
        grid.append(field);
      }
      fields.push(cells);
    }
    const hint = node('p', 'ac-hint cd-slots-hint', 'Comma-separated control ids: ' + ids.join(', ') + '.');
    const wrap = node('div', 'cd-slots-wrap');
    wrap.append(grid, datalist, hint);
    return wrap;
  }

  // ---- a group of options, with a heading for each nested block (Surface, Backdrop, …)
  function groupBody(group, host) {
    let last = '';
    for (const option of group.options) {
      const inner = option.group.slice((group.prefix || []).length).filter(key => !/^(user|agent|appearance)$/.test(key));
      const heading = inner.map(titleOf).join(' › ');
      if (heading && heading !== last) host.append(node('div', 'cd-subhead', heading));
      last = heading;
      host.append(optionBlock(option));
    }
  }

  // ---- the Theme panel: recipes, then the whole-chat values every part inherits
  let themeTimer = 0;
  const drawThemeLater = () => { clearTimeout(themeTimer); themeTimer = setTimeout(drawTheme, 0); };
  function drawTheme() {
    if (!web) return;
    const open = new Set([...themePanel.querySelectorAll('details[open]')].map(item => item.dataset.group));
    themePanel.replaceChildren(node('h3', 'cd-heading', 'Theme'),
      node('p', 'ac-hint', 'Pick a recipe to start from, then adjust it. Every part inherits these; click a part to fine-tune it.'));
    const recipes = node('div', 'cd-recipes');
    recipes.setAttribute('role', 'radiogroup');
    recipes.setAttribute('aria-label', 'Recipes');
    const current = lookOf(draft, looks);
    for (const look of [{id: 'default', label: 'Default', description: 'The app’s own look, with nothing of this agent’s.'}, ...looks]) {
      const tile = button('', () => {
        draft = look.id === 'default' ? {} : mergeLook(structuredClone(draft), look.patch);
        memory.clear();
        changed();
      }, 'cd-recipe');
      tile.setAttribute('role', 'radio');
      tile.setAttribute('aria-checked', String(current === look.id));
      tile.dataset.look = look.id;
      tile.append(node('span', 'cd-recipe-name', look.label || titleOf(look.id)), node('span', 'cd-recipe-text', look.description || ''));
      recipes.append(tile);
    }
    if (current === 'custom') recipes.append(node('p', 'ac-hint cd-recipe-custom', 'Custom: your changes don’t match one recipe.'));
    themePanel.append(recipes);
    for (const group of themeOptions(web.inherited, extras())) {
      const section = node('details', 'cd-group');
      section.dataset.group = group.title;
      section.open = open.size ? open.has(group.title) : !group.more;
      section.append(node('summary', 'cd-group-title', group.title));
      groupBody(group, section);
      themePanel.append(section);
    }
  }
  // A recipe's patch laid over the draft, path by path (as the server's look save does).
  function mergeLook(target, patch) {
    for (const path of diffPaths({}, patch)) setAt(target, path, getAt(patch, path));
    return target;
  }

  // ---- Design or Content, for the whole chat
  const modes = node('div', 'cd-views cd-whole-modes');
  modes.setAttribute('role', 'radiogroup');
  modes.setAttribute('aria-label', 'What to edit');
  for (const [id, label] of [['design', 'Design'], ['content', 'Content']]) {
    const item = button(label, () => setMode(id), 'cd-view');
    item.dataset.mode = id;
    item.setAttribute('role', 'radio');
    item.setAttribute('aria-checked', String(id === mode));
    modes.append(item);
  }
  modes.hidden = true;

  // ---- the sample chat
  const toolbar = node('div', 'cd-toolbar');
  const views = node('div', 'cd-views');
  views.setAttribute('role', 'radiogroup');
  views.setAttribute('aria-label', 'Layout');
  const viewButtons = VIEWS.map(([id, label]) => {
    const item = button(label, () => { view = id; paintViews(); popover.close(); if (mode === 'content') content.draw(); else schedulePreview(0); }, 'cd-view');
    item.dataset.view = id;
    item.setAttribute('role', 'radio');
    return item;
  });
  const paintViews = () => {
    for (const item of viewButtons) item.setAttribute('aria-checked', String(item.dataset.view === view));
    canvas.dataset.view = view;
  };
  views.append(...viewButtons);
  // A drop-down of the parts: picking one brings it into view, lights it and opens its options,
  // as a press on it in the sample would.
  const partLabel = (part, sub) => PARTS[part].title + (sub && part.endsWith('control') ? ': ' + titleOf(sub) : '');
  const partPicker = node('select', 'ac-input ac-input-sm cd-select cd-part-select');
  partPicker.setAttribute('aria-label', 'Pick a part of the chat');
  partPicker.append(new Option('Pick a part…', ''));
  for (const [part, sub] of PART_LIST) partPicker.append(new Option(partLabel(part, sub), part + '|' + sub));
  partPicker.addEventListener('change', () => {
    if (!partPicker.value) return;
    const [part, sub] = partPicker.value.split('|');
    pickFromList(part, sub);
  });
  const clickTip = node('span', 'ac-hint cd-tip', 'Or click any part of the chat.');
  toolbar.append(modes, views, partPicker, clickTip);
  const canvas = node('div', 'cd-canvas');
  const device = node('div', 'cd-device');
  device.dataset.designerFrame = '';
  const host = node('div', 'cd-host');
  // The footer's or header's layout grid: in Content mode it stands where that bar is in the sample.
  const board = node('div', 'cd-board');
  board.hidden = true;
  device.append(host, board);
  const launcherSlot = node('div', 'cd-launcher');
  launcherSlot.dataset.designerLauncher = '';
  const hover = node('div', 'cd-outline');
  // The picked part's glow sits in a clip box: over a message it is cut at the header's lower
  // edge and the message box's upper edge, so it never paints over either.
  const clip = node('div', 'cd-clip');
  const picked = node('div', 'cd-outline is-picked');
  clip.append(picked);
  hover.hidden = clip.hidden = true;
  canvas.append(device, launcherSlot, hover, clip);
  preview.append(toolbar, canvas);
  // The page's own scroller around the sample.
  function pageScroller() {
    let scroller = canvas.parentElement;
    while (scroller && scroller !== document.body && scroller !== document.documentElement) {
      const overflow = getComputedStyle(scroller).overflowY;
      if ((overflow === 'auto' || overflow === 'scroll') && scroller.scrollHeight > scroller.clientHeight) return scroller;
      scroller = scroller.parentElement;
    }
    return document.scrollingElement || document.documentElement;
  }
  // Where a part shows in the sample: the one instance, or for messages and panels the latest.
  function elementOf(part, sub) {
    const last = selector => [...host.querySelectorAll(selector)].filter(item => item.getClientRects().length).pop() || null;
    switch (part) {
      case 'frame': return host.querySelector('.chat-surface') || device;
      case 'window': return device;
      case 'launcher': return launcherSlot.firstElementChild ? launcherSlot : null;
      case 'header': return host.querySelector('.chat-panel-head');
      case 'header-control': return host.querySelector(`.chat-panel-head [data-chat-control="${sub}"]`);
      case 'bubble-agent': return last('.bubble-agent');
      case 'bubble-user': return last('.bubble-user');
      case 'panels': return last('.chat-panel-card, .chat-action, .v2-activity-group, #chat-action-panel, .chat-footer-notices');
      case 'chips': return last('footer.composer [data-composer-control="progress"], footer.composer .chat-progress, footer.composer .composer-zone-above')
        || last('[data-composer-control="progress"], .chat-progress, .composer-zone-above')
        // The idle sample shows no progress note: light the message box, which they sit on.
        || host.querySelector('footer.composer');
      case 'composer': return host.querySelector('footer.composer');
      case 'field': return host.querySelector('footer.composer [data-composer-control="input"]');
      case 'composer-control': return host.querySelector(`footer.composer [data-composer-control="${sub}"]`);
      default: return null;
    }
  }
  // The widget's window and launcher show only in the Widget layout, so picking one switches to it
  // and opens the part once the sample has drawn.
  let pendingPick = null;
  function pickFromList(part, sub) {
    if ((part === 'window' || part === 'launcher') && view !== 'widget') {
      view = 'widget';
      paintViews();
      popover.close();
      pendingPick = {part, sub};
      schedulePreview(0);
      return;
    }
    const element = elementOf(part, sub);
    // Wider than a phone the options open beside the part, so the page first brings it into view
    // (a phone's sheet brings the sample up itself).
    if (element && !sheet()) {
      const scroller = pageScroller();
      const box = element.getBoundingClientRect();
      const view = scroller === document.scrollingElement ? {top: 0, bottom: window.innerHeight} : scroller.getBoundingClientRect();
      // The save pill floats over the end of the page.
      const end = Math.min(view.bottom, window.innerHeight - pill.room());
      if (box.top < view.top + 12 || box.bottom > end - 12) scroller.scrollBy({top: box.top - view.top - Math.max(12, (view.bottom - view.top - box.height) / 3)});
    }
    popover.open({part, sub, element, listed: true}, (element || partPicker).getBoundingClientRect());
  }
  paintViews();

  // Every press inside the sample picks a part instead of working the chat; scrolling still works.
  const inside = target => canvas.contains(target) && !board.contains(target);
  for (const type of ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'touchstart', 'touchend', 'dblclick', 'contextmenu',
    'dragstart', 'submit', 'keydown', 'input', 'change']) {
    canvas.addEventListener(type, event => {
      if (!inside(event.target)) return;
      if (type === 'keydown' && event.key === 'Tab') return;
      event.stopPropagation();
      // Mouse down would focus the field; the rest would act. Touches and keys go on to scrolling and clicks.
      if (['mousedown', 'dblclick', 'contextmenu', 'dragstart', 'submit'].includes(type)) event.preventDefault();
    }, {capture: true});
  }
  // The part the Designer works on takes no drag, pinch, edge pull or wheel; a tap still opens it, for Cancel.
  for (const type of ['pointerdown', 'touchstart', 'wheel']) {
    canvas.addEventListener(type, event => {
      const busy = ask.busyPart();
      if (!busy) return;
      // The footer's or header's Content grid belongs to its bar and to every button in it.
      const barOf = part => ({header: 'header', 'header-control': 'header', composer: 'composer', 'composer-control': 'composer', field: 'composer'})[part] || '';
      if (board.contains(event.target) && popover.current && barOf(busy.part) && barOf(busy.part) === barOf(popover.current.part)) {
        event.stopImmediatePropagation();
        return;
      }
      const hit = event.target.closest?.('.cd-edge') ? popover.current : partOf(event.target);
      if (hit && hit.part === busy.part && (hit.sub || '') === (busy.sub || '')) event.stopImmediatePropagation();
    }, {capture: true});
  }
  canvas.addEventListener('click', event => {
    if (board.contains(event.target)) return;
    event.preventDefault();
    event.stopPropagation();
    if (gestured || event.target.closest?.('.cd-edge')) return;
    requestTouchVibration(event);
    const keyed = event.detail === 0;
    const found = wholeFirst((keyed ? partOf(event.target) : partAt(canvas, event.clientX, event.clientY, event.target)) || {part: view === 'widget' ? 'window' : 'frame', sub: '', element: device});
    const at = keyed ? (found.element || event.target).getBoundingClientRect() : {left: event.clientX, right: event.clientX, top: event.clientY, bottom: event.clientY};
    popover.open(found, at);
  }, {capture: true});
  canvas.addEventListener('pointermove', event => {
    if (event.pointerType !== 'mouse' || gesture) return;
    if (board.contains(event.target) || event.target.closest?.('.cd-edge') || edgeGesture) { hover.hidden = true; return; }
    const found = wholeFirst(partAt(canvas, event.clientX, event.clientY, event.target));
    outline(hover, found?.element);
  });
  // The footer and the header are full of controls, so the first press anywhere in one picks it
  // whole; once it or something in it is picked, presses in it pick the control under them.
  function wholeFirst(found) {
    const bar = found?.element?.closest?.('footer.composer, .chat-panel-head');
    if (!bar) return found;
    const now = popover.current?.element;
    if (now && bar.contains(now)) return found;
    return {part: bar.matches('footer.composer') ? 'composer' : 'header', sub: '', element: bar};
  }
  canvas.addEventListener('pointerleave', () => { hover.hidden = true; });
  function outline(box, element) {
    if (!element || !canvas.contains(element)) { box.hidden = true; return; }
    const a = element.getBoundingClientRect();
    const b = canvas.getBoundingClientRect();
    Object.assign(box.style, {left: a.left - b.left + 'px', top: a.top - b.top + 'px', width: a.width + 'px', height: a.height + 'px'});
    box.hidden = false;
  }
  // The part of the screen where `element` can be seen: inside the transcript that is the room
  // between the header and the message box, which both sit over it; anywhere else, the canvas.
  function region(element) {
    const b = canvas.getBoundingClientRect();
    const scroller = element.closest('#chat-messages');
    let top = b.top;
    let bottom = b.bottom;
    if (scroller) {
      const s = scroller.getBoundingClientRect();
      top = Math.max(top, s.top);
      bottom = Math.min(bottom, s.bottom);
      const surface = scroller.closest('.chat-surface') || scroller.parentElement;
      for (const head of surface.querySelectorAll(':scope > .chat-panel-head')) {
        const h = head.getBoundingClientRect();
        if (h.height && h.bottom < bottom) top = Math.max(top, h.bottom);
      }
      for (const foot of surface.querySelectorAll(':scope > footer.composer')) {
        const f = foot.getBoundingClientRect();
        if (f.height && f.top > top) bottom = Math.min(bottom, f.top);
      }
    }
    return {top, bottom, canvasTop: b.top, canvasLeft: b.left, scroller};
  }
  // Puts the glow on the picked part, cut to the room where that part can be seen.
  function trace(element) {
    if (!element || !canvas.contains(element)) { clip.hidden = true; return; }
    const room = region(element);
    const a = element.getBoundingClientRect();
    Object.assign(clip.style, {top: room.top - room.canvasTop + 'px', height: Math.max(0, room.bottom - room.top) + 'px'});
    Object.assign(picked.style, {left: a.left - room.canvasLeft + 'px', top: a.top - room.top + 'px', width: a.width + 'px', height: a.height + 'px'});
    clip.hidden = false;
  }
  // While a part is picked the glow follows it each frame, through the sample's resize and any
  // scroll inside the chat. When the pick moves to another part, the old glow shrinks away and the
  // new one grows in where it lands; the sample's own redraws move it without either.
  let following = 0;
  let glowOn = null; // the element the glow sits on now
  let glowKey = ''; // the pick it stands for
  let leaving = 0; // the old glow is shrinking away
  let followed = null; // what the running follow puts the glow on (#418)
  const still = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
  const glowKeyOf = () => {
    const current = popover.current;
    return current ? [current.part, current.sub, popover.mode, popover.layout?.cell, popover.layout?.control].join('|') : '';
  };
  function grow(element, key) {
    glowOn = element;
    glowKey = key;
    picked.classList.remove('is-out');
    picked.classList.add('is-from');
    trace(element);
    void picked.offsetWidth;
    picked.classList.remove('is-from');
  }
  function shrink() {
    if (leaving) return;
    picked.classList.add('is-out');
    leaving = setTimeout(() => {
      leaving = 0;
      glowOn = null;
      glowKey = '';
      picked.classList.remove('is-out');
      // #418: grow onto the new pick now, not on the next frame: under load that frame came late and
      // the glow was gone in between.
      const next = followed?.();
      if (next?.isConnected && canvas.contains(next)) grow(next, glowKeyOf());
      else clip.hidden = true;
    }, 170);
  }
  function follow(get) {
    cancelAnimationFrame(following);
    followed = get;
    const key = glowKeyOf();
    const step = () => {
      const element = get();
      // Gone in a redraw: the glow waits where it was for the part to be found again.
      if (!element?.isConnected) return;
      const moved = glowOn && element !== glowOn && !clip.hidden && (glowOn.isConnected || key !== glowKey);
      if (leaving || (moved && !still())) {
        shrink();
        if (glowOn?.isConnected) trace(glowOn);
      } else if (clip.hidden && !still()) grow(element, key);
      else { glowOn = element; glowKey = key; trace(element); }
      placeEdges();
      following = requestAnimationFrame(step);
    };
    step();
  }
  function unfollow() {
    cancelAnimationFrame(following);
    followed = null;
    edges.hidden = true;
    if (!clip.hidden && !still()) {
      shrink();
      // The glow keeps to its part while it shrinks.
      const element = glowOn;
      const step = () => { if (leaving && element?.isConnected) { trace(element); following = requestAnimationFrame(step); } };
      step();
    } else { clip.hidden = true; glowOn = null; glowKey = ''; }
  }

  // ---- drag and pinch on the picked part
  // A part with a margin takes a drag (press, hold and drag with a finger): where it is let go
  // sets its margin. A part with a size (its text, its height, or the widget window's width and
  // height) takes a two-finger pinch, or Ctrl and the scroll wheel. Each writes the layout shown.
  const tip = node('div', 'cd-gesture-tip');
  tip.hidden = true;
  tip.setAttribute('aria-live', 'polite');
  canvas.append(tip);
  function gestureOptions(part, sub) {
    if (!web || !part || !PARTS[part]) return {margin: null, padding: null, size: []};
    const options = partOptions(part, web.inherited, sub, extras()).flatMap(group => group.options);
    const numeric = option => option.spec.kind === 'number';
    const margin = options.find(option => option.path.at(-1) === 'margin_px' && option.spec.kind === 'box') || null;
    let size;
    if (part === 'window') size = ['width', 'height'].map(key => options.find(option => option.path.at(-1) === key && numeric(option)));
    else if (part.endsWith('-control')) size = [options.find(option => option.path.join('.').endsWith('surface.height_px'))];
    else size = [options.find(option => ['size_px', 'font_size_px'].includes(option.path.at(-1)) && numeric(option))
      || options.find(option => option.path.at(-1) === 'height_px' && numeric(option))];
    const padding = options.find(option => option.path.at(-1) === 'padding_px' && option.spec.kind === 'box') || null;
    return {margin, padding, size: size.filter(Boolean)};
  }
  // The row a gesture writes: the one the layout on show follows.
  // How the sample's gestures work on a part, for its options' hint.
  function gestureHint(part, sub) {
    const {margin, padding, size} = gestureOptions(part, sub);
    const touch = matchMedia('(pointer: coarse)').matches;
    const mouse = matchMedia('(hover: hover) and (pointer: fine)').matches;
    let drag = margin ? 'Drag it in the sample, any way, to set its margin.' : '';
    if (margin && mouse) drag += ' Drag one of its edges to move just that side' + (padding ? ', or hold Alt to set its padding' : '') + '; click an edge to jump to its option.';
    if (part === 'window' && mouse && size.length) drag = 'Drag its sides to set its width and its lower edge to set its height.';
    const pinch = size.length ? (touch ? 'Pinch it with two fingers to change its ' : 'Pinch on a trackpad, or hold Ctrl and scroll, to change its ')
      + (size.length > 1 ? 'size.' : sizeName(size[0]).toLowerCase() + '.') : '';
    return [drag, pinch].filter(Boolean).map(text => ' ' + text).join('');
  }
  function rowNow(option) {
    const rows = rowsOf(option, draft, effective, memory);
    return rows.find(row => row.kind === 'split' && row.layers.includes(view)) || rows.find(row => row.kind === 'common');
  }
  function marginOf(value, element) {
    if (typeof value === 'number') return [value, value, value, value];
    if (Array.isArray(value) && value.length && value.every(item => typeof item === 'number')) {
      const [top, right = top, bottom = top, left = right] = value;
      return [top, right, bottom, left];
    }
    const style = getComputedStyle(element);
    return ['Top', 'Right', 'Bottom', 'Left'].map(side => Math.max(0, Math.round(parseFloat(style['margin' + side]) || 0)));
  }
  // The widget window's size is drawn in px; one set as a share of the browser window is shown, and written back, as that
  // share of this window.
  function pxPer(option) {
    const key = option.path.at(-1);
    const unit = option.component === 'widget.window' ? getAt(effective?.components, ['widget.window', view, 'window', key + '_unit']) : '';
    return unit === '%' ? (key === 'height' ? window.innerHeight : window.innerWidth) / 100 : 1;
  }
  function sizeOf(option, element) {
    const value = rowNow(option)?.value;
    if (typeof value === 'number') return Math.round(value * pxPer(option));
    const key = option.path.at(-1);
    if (key === 'width') return element.offsetWidth;
    if (key === 'height' || key === 'height_px') return element.offsetHeight;
    const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT,
      {acceptNode: text => (text.textContent.trim() ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP)});
    return Math.round(parseFloat(getComputedStyle(walker.nextNode()?.parentElement || element).fontSize) || 14);
  }
  const sizeName = option => (option.component === 'widget.launcher' ? 'Size' : {width: 'Width', height: 'Height', height_px: 'Height'}[option.path.at(-1)] || 'Text size');
  function clampSize(option, value) {
    const key = option.path.at(-1);
    const low = Math.max(option.spec.min ?? 0, key === 'width' || key === 'height' ? 200 : key === 'height_px' ? 0 : 6);
    return Math.max(low, Math.min(option.spec.max ?? 4000, Math.round(value)));
  }
  let gesture = null;
  let held = null; // a part whose drag or pinch shows until the sample redraws
  let gestured = false; // the click that ends a gesture picks nothing
  const settleClick = () => { gestured = true; setTimeout(() => { gestured = false; }, 400); };
  function gestureTarget() {
    const current = popover.current;
    if (!current || !board.hidden) return null;
    const element = current.part === 'window' ? device : current.element;
    if (!element?.isConnected || !canvas.contains(element)) return null;
    const {margin, padding, size} = gestureOptions(current.part, current.sub);
    return margin || size.length ? {element, margin, padding, size} : null;
  }
  const within = (element, x, y) => {
    const box = element.getBoundingClientRect();
    return x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;
  };
  function showTip(element, text) {
    const a = element.getBoundingClientRect();
    const b = canvas.getBoundingClientRect();
    tip.textContent = text;
    tip.hidden = false;
    const above = a.top - b.top - tip.offsetHeight - 8;
    Object.assign(tip.style, {left: Math.min(b.width - tip.offsetWidth / 2 - 4, Math.max(tip.offsetWidth / 2 + 4, a.left - b.left + a.width / 2)) + 'px',
      top: (above > 4 ? above : Math.min(b.height - tip.offsetHeight - 4, a.bottom - b.top + 8)) + 'px'});
  }
  function dragStart(target, x, y) {
    gesture = {kind: 'drag', ...target, x, y, base: marginOf(rowNow(target.margin)?.value, target.element), value: null};
    target.element.classList.add('is-gesturing');
    hover.hidden = true;
    dragMove(x, y);
  }
  function dragMove(x, y) {
    const {base, element, margin} = gesture;
    const dx = Math.round(x - gesture.x);
    const dy = Math.round(y - gesture.y);
    const keep = value => Math.max(margin.spec.min ?? 0, Math.min(margin.spec.max ?? 64, value));
    const [top, right, bottom, left] = base;
    gesture.value = [keep(top + dy), keep(right - dx), keep(bottom - dy), keep(left + dx)];
    // The sample shows the margin itself, so the part lands where it will stay.
    element.style.margin = gesture.value.map(item => item + 'px').join(' ');
    showTip(element, 'Margin ' + gesture.value.join(' ') + ' px');
  }
  function pinchStart(target) {
    gesture = {kind: 'pinch', ...target, bases: target.size.map(option => sizeOf(option, target.element)), scale: 1, values: null};
    target.element.classList.add('is-gesturing');
    hover.hidden = true;
  }
  function pinchMove(scale) {
    const {size, bases, element} = gesture;
    gesture.scale = Math.max(0.25, Math.min(4, scale));
    gesture.values = size.map((option, index) => clampSize(option, bases[index] * gesture.scale));
    element.style.scale = String(Math.round(gesture.values[0] / bases[0] * 1000) / 1000);
    showTip(element, size.length > 1 ? 'Size ' + gesture.values.join(' × ') + ' px' : sizeName(size[0]) + ' ' + gesture.values[0] + ' px');
  }
  function gestureEnd(commit) {
    const done = gesture;
    gesture = null;
    if (!done) return;
    clearTimeout(wheelTimer);
    tip.hidden = true;
    done.element.classList.remove('is-gesturing');
    let wrote = false;
    if (commit && done.kind === 'drag' && done.value && !same(done.value, done.base)) {
      const value = done.value.every(item => item === done.value[0]) ? done.value[0] : done.value;
      const row = rowNow(done.margin);
      if (row) { setRowValue(done.margin, row, value, draft); wrote = true; }
    }
    if (commit && done.kind === 'pinch' && done.values && !same(done.values, done.bases)) {
      done.size.forEach((option, index) => {
        const row = rowNow(option);
        if (row) { setRowValue(option, row, Math.round(done.values[index] / pxPer(option)), draft); wrote = true; }
      });
    }
    if (wrote) {
      // The moved part stays where it was let go until the sample draws it there.
      held = done.element;
      changed();
      schedulePreview(0);
    } else done.element.style.margin = done.element.style.scale = '';
  }
  const same = (a, b) => a.length === b.length && a.every((item, index) => item === b[index]);
  function letGo() { if (held) { held.style.margin = held.style.padding = held.style.scale = ''; held = null; } }
  // The picked part takes no scroll or swipe from a finger, so a drag on it in any direction is
  // the part's own (on a phone, a sideways swipe would otherwise go to the page or the app).
  let grabbed = null;
  function markGrab() {
    const target = gestureTarget();
    const next = target?.margin ? target.element : null;
    if (grabbed && grabbed !== next) grabbed.classList.remove('cd-grab');
    grabbed = next;
    next?.classList.add('cd-grab');
  }
  // A mouse drags the picked part once it moves a few pixels from the press.
  let press = null;
  canvas.addEventListener('pointerdown', event => {
    if (event.pointerType !== 'mouse' || event.button !== 0) return;
    if (event.target.closest?.('.cd-edge')) { press = null; return; }
    const target = gestureTarget();
    press = target?.margin && within(target.element, event.clientX, event.clientY) ? {target, x: event.clientX, y: event.clientY} : null;
  }, {capture: true});
  window.addEventListener('pointermove', event => {
    if (event.pointerType !== 'mouse') return;
    if (gesture?.kind === 'drag') { dragMove(event.clientX, event.clientY); return; }
    if (press && Math.hypot(event.clientX - press.x, event.clientY - press.y) > 4) {
      dragStart(press.target, press.x, press.y);
      press = null;
      dragMove(event.clientX, event.clientY);
    }
  }, {capture: true});
  // On the window's capture side, ahead of the sample's own listeners, which stop presses there.
  window.addEventListener('pointerup', event => {
    if (event.pointerType !== 'mouse') return;
    press = null;
    if (gesture?.kind === 'drag') { gestureEnd(true); settleClick(); }
  }, {capture: true});
  // A finger on the picked part drags it; anywhere else it scrolls the chat. Two fingers pinch
  // it, and the page does not zoom.
  let hold = null;
  const apart = touches => Math.hypot(touches[0].clientX - touches[1].clientX, touches[0].clientY - touches[1].clientY);
  canvas.addEventListener('touchstart', event => {
    if (board.contains(event.target)) return;
    if (event.touches.length >= 2) {
      hold = null;
      if (gesture?.kind === 'drag') { event.preventDefault(); return; }
      const target = gestureTarget();
      if (!target?.size.length) return;
      event.preventDefault();
      pinchStart(target);
      gesture.from = apart(event.touches) || 1;
      return;
    }
    const target = gestureTarget();
    const touch = event.touches[0];
    hold = target?.margin && within(target.element, touch.clientX, touch.clientY) ? {target, x: touch.clientX, y: touch.clientY, event} : null;
  }, {capture: true, passive: false});
  canvas.addEventListener('touchmove', event => {
    if (gesture?.kind === 'pinch') {
      event.preventDefault();
      if (event.touches.length >= 2) pinchMove(apart(event.touches) / gesture.from);
      return;
    }
    if (gesture?.kind === 'drag') {
      event.preventDefault();
      dragMove(event.touches[0].clientX, event.touches[0].clientY);
      return;
    }
    if (!hold) return;
    // From the first move, so the browser never starts a scroll or a swipe of its own.
    event.preventDefault();
    const {clientX: x, clientY: y} = event.touches[0];
    if (Math.hypot(x - hold.x, y - hold.y) <= 6) return;
    const {target, x: fromX, y: fromY} = hold;
    hold = null;
    requestTouchVibration(event);
    dragStart(target, fromX, fromY);
    dragMove(x, y);
  }, {capture: true, passive: false});
  const touchDone = event => {
    hold = null;
    if (!gesture) return;
    if (gesture.kind === 'pinch' && event.touches.length >= 2) return;
    if (gesture.kind === 'drag' && event.touches.length) return;
    gestureEnd(event.type === 'touchend');
    settleClick();
  };
  canvas.addEventListener('touchend', touchDone, {capture: true});
  canvas.addEventListener('touchcancel', touchDone, {capture: true});
  // A trackpad's pinch, or Ctrl and the scroll wheel, resizes the picked part.
  let wheelTimer = 0;
  canvas.addEventListener('wheel', event => {
    if (!event.ctrlKey) return;
    if (gesture && gesture.kind !== 'pinch') return;
    const target = gesture || gestureTarget();
    if (!target?.size.length) return;
    event.preventDefault();
    if (!gesture) pinchStart(target);
    pinchMove(gesture.scale * Math.exp(-event.deltaY / 400));
    clearTimeout(wheelTimer);
    wheelTimer = setTimeout(() => gestureEnd(true), 450);
  }, {passive: false});
  document.addEventListener('keydown', event => {
    if (event.key !== 'Escape' || (!gesture && !edgeGesture && !edgePress)) return;
    event.stopImmediatePropagation();
    press = edgePress = null;
    gestureEnd(false);
    edgeEnd(false);
  }, {capture: true});
  // ---- edge handles, for a mouse
  // With a mouse, the picked part's four edges are handles. Dragging one moves that edge alone:
  // the margin on that side, or with Alt held the part's padding. Clicking one opens the option it
  // sets. On the widget's window the side edges set its width and the lower edge its height.
  const fine = matchMedia('(hover: hover) and (pointer: fine)');
  const SIDES = ['top', 'right', 'bottom', 'left'];
  const edges = node('div', 'cd-edges');
  edges.hidden = true;
  const edgeOf = {};
  for (const side of SIDES) {
    const handle = node('div', 'cd-edge');
    handle.dataset.side = side;
    edges.append(handle);
    edgeOf[side] = handle;
  }
  canvas.append(edges);
  let edgeCache = {key: null, value: null};
  let edgeGesture = null;
  let edgePress = null;
  // What the edges of the picked part set, worked out once per pick.
  function edgeTarget() {
    if (!fine.matches || leaving || gesture || !popover.current || !board.hidden) return null;
    const key = glowKeyOf() + '|' + view;
    if (edgeCache.key !== key) {
      const target = gestureTarget();
      let value = null;
      if (target && popover.current.part === 'window') {
        const width = target.size.find(option => option.path.at(-1) === 'width');
        const height = target.size.find(option => option.path.at(-1) === 'height');
        if (width || height) value = {part: 'window', width, height, sides: {top: null, right: width, bottom: height, left: width}};
      } else if (target?.margin) value = {part: popover.current.part, margin: target.margin, padding: target.padding};
      edgeCache = {key, value};
    }
    const value = edgeCache.value;
    const element = value && (value.part === 'window' ? device : popover.current.element);
    return element?.isConnected ? {...value, element} : null;
  }
  // The option an edge sets, with Alt held or not.
  function edgeOption(target, side, alt) {
    if (target.part === 'window') return target.sides[side] || null;
    return alt && target.padding ? target.padding : target.margin;
  }
  function edgeTitle(target, side, alt) {
    if (target.part === 'window') return side === 'bottom' ? 'Drag to set the window’s height.' : 'Drag to set the window’s width.';
    return 'Drag to set the ' + side + ' margin' + (target.padding ? ' (hold Alt for padding)' : '') + '; click for its option.';
  }
  // Keeps the handles on the picked part's edges, cut to the room where the part shows.
  function placeEdges() {
    const target = edgeGesture || edgeTarget();
    if (!target) { edges.hidden = true; return; }
    const element = target.element;
    const room = region(element);
    const a = element.getBoundingClientRect();
    const left = a.left - room.canvasLeft;
    const right = a.right - room.canvasLeft;
    const top = a.top - room.canvasTop;
    const bottom = a.bottom - room.canvasTop;
    const low = room.top - room.canvasTop;
    const high = room.bottom - room.canvasTop;
    const from = Math.max(top, low);
    const to = Math.min(bottom, high);
    // Clear of the corners, so a small control keeps some middle to press.
    const inset = side => Math.min(6, side / 4);
    const place = (side, on, box) => {
      const handle = edgeOf[side];
      handle.hidden = !on || !edgeOption(target, side, false);
      if (handle.hidden) return;
      handle.style.left = box.left + 'px';
      handle.style.top = box.top + 'px';
      handle.style.width = box.width + 'px';
      handle.style.height = box.height + 'px';
      if (!edgeGesture) handle.title = edgeTitle(target, side, false);
    };
    const wide = Math.max(0, a.width - 2 * inset(a.width));
    const tall = Math.max(0, to - from - 2 * inset(to - from));
    place('top', top >= low - 1 && top <= high + 1, {left: left + inset(a.width), top, width: wide, height: 0});
    place('bottom', bottom >= low - 1 && bottom <= high + 1, {left: left + inset(a.width), top: bottom, width: wide, height: 0});
    place('left', tall > 6, {left, top: from + inset(to - from), width: 0, height: tall});
    place('right', tall > 6, {left: right, top: from + inset(to - from), width: 0, height: tall});
    edges.hidden = false;
    edges.classList.toggle('is-dragging', Boolean(edgeGesture));
    for (const side of SIDES) edgeOf[side].classList.toggle('is-active', edgeGesture?.side === side);
  }
  const twoOf = value => {
    if (typeof value === 'number') return [value, value];
    if (Array.isArray(value) && value.length && value.every(item => typeof item === 'number')) return [value[0], value[1] ?? value[0]];
    return null;
  };
  function paddingOf(value, element) {
    const known = twoOf(value);
    if (known) return known;
    const style = getComputedStyle(element);
    return [Math.round(parseFloat(style.paddingTop) || 0), Math.round(parseFloat(style.paddingLeft) || 0)];
  }
  function edgeStart(press) {
    const {target, side, alt, x, y} = press;
    const option = edgeOption(target, side, alt);
    const kind = target.part === 'window' ? 'size' : option === target.padding ? 'padding' : 'margin';
    const row = rowNow(option);
    const base = kind === 'margin' ? marginOf(row?.value, target.element)
      : kind === 'padding' ? paddingOf(row?.value, target.element)
        : sizeOf(option, target.element);
    edgeGesture = {...target, side, kind, option, x, y, base, value: null};
    target.element.classList.add('is-gesturing');
    hover.hidden = true;
  }
  function edgeMove(x, y) {
    const done = edgeGesture;
    const dx = Math.round(x - done.x);
    const dy = Math.round(y - done.y);
    const {side, kind, option, element, base} = done;
    const keep = value => Math.max(option.spec.min ?? 0, Math.min(option.spec.max ?? 64, value));
    if (kind === 'margin') {
      // The edge follows the pointer: the top and left margins grow as their edge moves in, the
      // bottom and right ones as their edge moves back.
      const next = [...base];
      const index = SIDES.indexOf(side);
      next[index] = keep(base[index] + {top: dy, right: -dx, bottom: -dy, left: dx}[side]);
      done.value = next;
      element.style.margin = next.map(item => item + 'px').join(' ');
      showTip(element, 'Margin ' + side + ' ' + next[index] + ' px');
    } else if (kind === 'padding') {
      // Out from the middle grows the padding; it is even on both sides, so half the move each.
      const out = {top: -dy, right: dx, bottom: dy, left: -dx}[side];
      const next = [...base];
      const index = side === 'top' || side === 'bottom' ? 0 : 1;
      next[index] = keep(base[index] + Math.round(out / 2));
      done.value = next;
      element.style.padding = next[0] + 'px ' + next[1] + 'px';
      showTip(element, 'Padding ' + next.join(' ') + ' px');
    } else {
      // The window stands in the middle of the sample, so its width grows on both sides at once.
      const grow = {right: 2 * dx, left: -2 * dx, bottom: dy}[side] || 0;
      done.value = clampSize(option, base + grow);
      element.style.setProperty(side === 'bottom' ? '--cd-window-h' : '--cd-window-w', done.value + 'px');
      showTip(element, sizeName(option) + ' ' + done.value + ' px');
    }
  }
  function edgeEnd(commit) {
    const done = edgeGesture;
    edgeGesture = null;
    if (!done) return;
    tip.hidden = true;
    done.element.classList.remove('is-gesturing');
    const changedValue = done.value !== null && (Array.isArray(done.value) ? !same(done.value, done.base) : done.value !== done.base);
    const row = changedValue && commit ? rowNow(done.option) : null;
    if (row) {
      let value = done.value;
      if (Array.isArray(value) && value.every(item => item === value[0])) value = value[0];
      if (done.kind === 'size') value = Math.round(value / pxPer(done.option));
      setRowValue(done.option, row, value, draft);
      held = done.element;
      changed();
      schedulePreview(0);
    } else {
      done.element.style.margin = done.element.style.padding = '';
      if (done.kind === 'size') sizeWindow();
    }
  }
  // Opens the option an edge sets in the part's options, scrolled to and lit for a moment.
  function showOption(option) {
    if (!option || !popover.current) return;
    const group = partOptions(popover.current.part, web.inherited, popover.current.sub, extras())
      .find(item => item.options.some(entry => entry.id === option.id))
      || (popover.current.part === 'frame' && view === 'widget'
        ? partOptions('window', web.inherited, '', extras()).find(item => item.options.some(entry => entry.id === option.id)) : null);
    const section = group && [...document.querySelectorAll('.cd-pop details.cd-group')].find(item => item.dataset.group === group.title);
    if (section && !section.open) section.open = true;
    const light = (tries = 0) => {
      const block = [...document.querySelectorAll('.cd-pop .cd-option')].find(item => item.dataset.option === option.id);
      if (!block) { if (tries < 5) requestAnimationFrame(() => light(tries + 1)); return; }
      block.scrollIntoView({block: 'nearest', behavior: still() ? 'auto' : 'smooth'});
      block.classList.remove('is-found');
      void block.offsetWidth;
      block.classList.add('is-found');
      setTimeout(() => block.classList.remove('is-found'), 1400);
      block.querySelector('input, select, button')?.focus({preventScroll: true});
    };
    requestAnimationFrame(() => light());
  }
  canvas.addEventListener('pointerdown', event => {
    const handle = event.target.closest?.('.cd-edge');
    if (!handle || event.pointerType !== 'mouse' || event.button !== 0) return;
    event.preventDefault();
    const target = edgeTarget();
    edgePress = target ? {target, side: handle.dataset.side, alt: event.altKey, x: event.clientX, y: event.clientY} : null;
  }, {capture: true});
  window.addEventListener('pointermove', event => {
    if (event.pointerType !== 'mouse') return;
    if (edgeGesture) { edgeMove(event.clientX, event.clientY); return; }
    if (edgePress && Math.hypot(event.clientX - edgePress.x, event.clientY - edgePress.y) > 3) {
      edgeStart(edgePress);
      edgePress = null;
      edgeMove(event.clientX, event.clientY);
    }
  }, {capture: true});
  window.addEventListener('pointerup', event => {
    if (event.pointerType !== 'mouse') return;
    if (edgeGesture) { edgeEnd(true); settleClick(); return; }
    if (edgePress) {
      const {target, side, alt} = edgePress;
      edgePress = null;
      settleClick();
      showOption(edgeOption(target, side, alt));
    }
  }, {capture: true});
  // Alt shows which handles set padding while the pointer is over the sample.
  for (const type of ['keydown', 'keyup']) {
    window.addEventListener(type, event => {
      if (event.key === 'Alt') edges.classList.toggle('is-padding', event.type === 'keydown' && Boolean(edgeCache.value?.padding));
    });
  }
  window.addEventListener('blur', () => edges.classList.remove('is-padding'));
  // The widget's window in the sample takes its width and height from the design.
  let windowShown = {};
  let cardLook = null;
  function sizeWindow() {
    const look = view === 'widget' ? windowShown : {};
    for (const [key, name, whole] of [['width', '--cd-window-w', window.innerWidth], ['height', '--cd-window-h', window.innerHeight]]) {
      if (typeof look[key] === 'number') device.style.setProperty(name, (look[key + '_unit'] === '%' ? Math.round(look[key] * whole / 100) : look[key]) + 'px');
      else device.style.removeProperty(name);
    }
  }
  // Scrolls the transcript, gently, so the picked message shows whole between header and message
  // box (its top, if it is taller than that room).
  function reveal(element) {
    if (!element?.isConnected) return;
    const room = region(element);
    if (!room.scroller) return;
    const a = element.getBoundingClientRect();
    const gap = 12;
    let delta = 0;
    if (a.top < room.top + gap) delta = a.top - room.top - gap;
    else if (a.bottom > room.bottom - gap) delta = Math.min(a.bottom - room.bottom + gap, a.top - room.top - gap);
    if (Math.abs(delta) > 1) room.scroller.scrollBy({top: delta, behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth'});
  }

  let savedFiles = null;
  async function loadSavedFiles() {
    const files = [...AGENT_FILES, 'chat-widget.json'];
    const entries = await Promise.all(PROFILES.map(async profile => [profile,
      Object.fromEntries(await Promise.all(files.map(async file => [file, await loadChatConfig(file, {agent: agentId, profile, fresh: true})])))]));
    savedFiles = Object.fromEntries(entries);
  }
  const meta = () => ({name: document.querySelector('.identity-profile-name')?.textContent || agentId, avatar_color: identity()?.avatar_color || '', avatar_image: identity()?.avatar_image || ''});
  let previewTimer = 0;
  let drawing = Promise.resolve();
  let drawsQueued = 0;
  // The sample is aria-busy from an edit until its redraw shows (debounced, then drawn in turn), so
  // assistive technology and the page's browser test can wait for the redrawn sample.
  function schedulePreview(delay = 250) {
    clearTimeout(previewTimer);
    device.setAttribute('aria-busy', 'true');
    previewTimer = setTimeout(() => {
      previewTimer = 0;
      drawsQueued++;
      drawing = drawing.then(drawPreview).catch(failure => { status.textContent = 'The sample chat could not draw: ' + failure.message; })
        .finally(() => { if (--drawsQueued === 0 && !previewTimer) device.removeAttribute('aria-busy'); });
    }, delay);
  }
  async function drawPreview() {
    if (!web || !body.isConnected) return;
    if (!savedFiles) await loadSavedFiles();
    const overlay = structuredClone(draft);
    const now = effective;
    const docs = profile => draftFiles(savedFiles[profile] || {}, now, overlay, profile);
    const scroller = host.querySelector('#chat-messages');
    const top = scroller ? scroller.scrollTop : null;
    const {mountSample} = await import('../../../../chat/preview/preview.js');
    cardLook = null;
    await mountSample(host, view, {agentId, meta: meta(), docs, label: false});
    letGo();
    // The sample shows, but nothing in it takes the keyboard.
    for (const field of host.querySelectorAll('textarea, input')) { field.readOnly = true; field.tabIndex = -1; }
    const next = host.querySelector('#chat-messages');
    if (next && top !== null) next.scrollTop = top;
    const windowLook = docs('widget')['chat-widget.json']?.window || {};
    windowShown = windowLook;
    paintWindow();
    sizeWindow();
    await drawLauncher(docs);
    // The picked part is found again in the new sample, so its glow stays on. A message or panel
    // pressed in the sample is one of many, so its glow goes unless it was picked from the list.
    const picked = popover.current;
    if (picked?.element && !picked.element.isConnected) {
      const many = ['bubble-agent', 'bubble-user', 'panels'].includes(picked.part) && !picked.listed;
      const again = many ? null : elementOf(picked.part, picked.sub);
      if (again) { picked.element = again; follow(() => popover.focus()); } else unfollow();
      markGrab();
    }
    if (pendingPick) { const {part, sub} = pendingPick; pendingPick = null; pickFromList(part, sub); }
    markBusy();
  }
  // The Widget sample is clipped and shadowed as the real window is (chat/widget/window.js paintLook):
  // the chat card's corners and outer shadow, or the window's own radius until the card reports them.
  function paintWindow() {
    const look = view === 'widget' ? cardLook : null;
    const {radius} = windowShown || {};
    device.style.borderRadius = look?.radius || (view === 'widget' && typeof radius === 'number' ? radius + 'px' : '');
    device.style.boxShadow = look ? look.shadow || 'none' : '';
    device.style.border = look ? '0' : '';
  }
  host.addEventListener('chat:window', event => {
    if (event.detail?.action !== 'look') return;
    cardLook = event.detail;
    paintWindow();
  });
  let launcher = null;
  let bubbles = null;
  let bubbleTimer = 0;
  let sampleUntil = 0; // when the sample message goes again; a redraw of the button meanwhile keeps it
  // A sample message by the button: its bubble, its count, and how its pictures react.
  function tryMessage() {
    sampleUntil = Date.now() + 5000;
    showSample();
  }
  function showSample() {
    const left = sampleUntil - Date.now();
    if (!bubbles || left <= 0) return;
    clearTimeout(bubbleTimer);
    bubbles.setItems([]);
    bubbles.setItems([{id: 'sample', text: 'Need a hand? Ask me anything.'}]);
    bubbleTimer = setTimeout(() => bubbles?.setItems([]), left);
  }
  async function drawLauncher(docs) {
    clearTimeout(bubbleTimer);
    bubbles = null;
    launcher?.destroy();
    launcher = null;
    launcherSlot.replaceChildren();
    if (view !== 'widget') return;
    const {createChatLauncher, createLauncherBubbles, themedProfile} = await import('../../../../chat/widget/window.js');
    const light = document.body.classList.contains('light-mode');
    launcher = createChatLauncher({agent: meta(), profile: themedProfile(docs('widget')['chat-widget.json'] || {}, light),
      storageKey: 'webagent.designer.launcher'});
    launcherSlot.append(launcher.element);
    bubbles = createLauncherBubbles(launcher);
    showSample();
  }

  // ---- the whole-chat templates, above the sample
  function drawTemplates() {
    if (!web) return;
    const current = chatTemplateOf(lookOnly(draft), chatTemplates.map(template => ({...template, overlay: lookOnly(template.overlay)})));
    if (current !== 'custom') startedFrom = current;
    const list = node('div', 'cd-chat-template-list');
    list.setAttribute('role', 'radiogroup');
    list.setAttribute('aria-label', 'Chat style template');
    const choices = [{id: 'default', name: `${brand.name} default`, description: 'No template: the app’s own look, with nothing of this agent’s.'},
      ...chatTemplates];
    for (const template of choices) {
      const tile = button('', () => {
        // A style brings its own layout; controls this agent arranged itself stay where they are.
        draft = pickStyle(template.id === 'default' ? {} : template.overlay, draft, chatTemplates.map(item => item.overlay));
        startedFrom = template.id;
        memory.clear();
        changed();
      }, 'cd-recipe cd-chat-template');
      tile.setAttribute('role', 'radio');
      tile.setAttribute('aria-checked', String(current === template.id));
      tile.dataset.chatTemplate = template.id;
      tile.append(node('span', 'cd-recipe-name', template.name), node('span', 'cd-recipe-text', template.description || ''));
      list.append(tile);
    }
    const base = choices.find(template => template.id === startedFrom);
    const note = current === 'custom'
      ? (base ? 'Custom: ' + base.name + ' with your changes.' : 'Custom: your changes don’t match one template.')
      : 'Pick a whole chat style to start from, then click any part of the sample to change it. Nothing is saved until you press Save.';
    templateBar.replaceChildren(node('h3', 'cd-heading', 'Chat style template'), node('p', 'ac-hint cd-chat-template-note', note), list);
  }

  // ---- controls: the setups, and the Content mode
  const rightsLabel = path => {
    if (path[0] === 'setup') return 'Controls setup';
    const [group, id] = String(path[1] || '').split('.');
    const lowest = getAt(rightsDraft, path);
    return (catalogue.controls?.[group]?.[id]?.title || id) + ': ' + (lowest ? levelName(lowest) + ' and up' : 'as in the setup');
  };
  const levelName = id => levels?.levels?.[id]?.name || titleOf(id);
  function drawSetups() {
    setupBar.hidden = !rights;
    if (!rights) return;
    const list = node('div', 'cd-chat-template-list');
    list.setAttribute('role', 'radiogroup');
    list.setAttribute('aria-label', 'Controls setup');
    const own = Object.keys(rightsDraft.who || {}).length || JSON.stringify(dropArrangement(draft)) !== JSON.stringify(draft);
    for (const [id, setup] of Object.entries(catalogue.setups)) {
      const tile = button('', async () => {
        if (own && !await confirmDialog({title: 'Use “' + setup.title + '”?', text: 'It replaces where this agent’s controls sit and who sees them. The style stays.', approveLabel: 'Use setup'})) return;
        rightsDraft = {setup: id};
        draft = dropArrangement(draft);
        memory.clear();
        changed();
      }, 'cd-recipe cd-chat-template');
      tile.setAttribute('role', 'radio');
      tile.setAttribute('aria-checked', String(setupOf() === id));
      tile.dataset.setup = id;
      tile.append(node('span', 'cd-recipe-name', setup.title), node('span', 'cd-recipe-text', setup.description || ''));
      list.append(tile);
    }
    setupBar.replaceChildren(node('h3', 'cd-heading', 'Controls'), node('p', 'ac-hint cd-chat-template-note',
      own ? 'With your changes. Picking a setup replaces them.' : 'Which buttons and menus the chat has, and who sees them. Change them one by one under Content.'), list);
  }
  const content = createContentBoard({
    read: () => ({catalogue, record: {setup: setupOf(), who: rightsDraft.who || {}}, order: ladder, level, effective, inherited: web.inherited, view, savedAt: rights?.updated_at || 0}),
    edit: change => {
      const record = {setup: setupOf(), who: {...(rightsDraft.who || {})}};
      const before = record.who;
      change(draft, {effective, inherited: web.inherited, record});
      if (record.who !== before) {
        // A choice that says what the setup says is not a change.
        const plain = {setup: record.setup, who: {}};
        const who = Object.fromEntries(Object.entries(record.who).filter(([key, lowest]) => whoHas(catalogue, plain, key) !== lowest));
        if (Object.keys(who).length) rightsDraft.who = who; else delete rightsDraft.who;
      }
      changed();
    },
  });
  content.element.hidden = true;
  preview.append(content.element);
  function setMode(next) {
    mode = next;
    popover.close();
    for (const item of modes.children) item.setAttribute('aria-checked', String(item.dataset.mode === mode));
    const editing = mode === 'content';
    content.element.hidden = !editing;
    canvas.hidden = themePanel.hidden = partPicker.hidden = clickTip.hidden = editing;
    layout.classList.toggle('is-content', editing);
    if (editing) content.draw(); else schedulePreview(0);
  }

  // The level is always in the pill. It decides only which controls show, so picking one while the
  // look is edited opens Content at that level.
  const showLevel = () => pill.setLevel({levels: ladder.map(id => ({id, name: levelName(id), refusal: () => levelRefusal(agentId, identity(), id, levelName(id))})), value: level,
    onChange: id => { level = id; if (mode === 'content') content.draw(); else setMode('content'); }});

  // ---- a part's templates: the app's look, or a template or look cut to this part
  function templateStrip(part, sub, title) {
    const strip = node('div', 'cd-templates');
    strip.append(node('span', 'cd-templates-label', 'Start from'));
    const chips = node('div', 'cd-template-list');
    chips.setAttribute('role', 'radiogroup');
    chips.setAttribute('aria-label', 'Templates for ' + title);
    const templates = partTemplates(part, asPartSources(chatTemplates, looks), sub);
    const current = templateOf(withWidgetLayout(draft), part, templates, sub);
    const choices = [{id: 'default', label: 'App look', description: 'Build it from scratch: none of this agent’s own values for this part.'}, ...templates];
    for (const template of choices) {
      const chip = button(template.label, () => {
        const before = structuredClone(draft);
        if (template.id === 'default') clearPart(draft, part, sub); else applyTemplate(draft, part, template, sub);
        draft = withWidgetLayout(draft, before);
        memory.clear();
        changed();
      }, 'cd-template');
      chip.setAttribute('role', 'radio');
      chip.setAttribute('aria-checked', String(current === template.id));
      chip.dataset.template = template.id;
      chip.title = template.description;
      chips.append(chip);
    }
    if (current === 'custom') chips.append(node('span', 'cd-template cd-template-custom', 'Custom'));
    strip.append(chips);
    if (!templates.length) strip.append(node('p', 'ac-hint cd-templates-hint', 'No template changes this part yet; the Theme recipes still apply.'));
    return strip;
  }

  // ---- the pop-up (a sheet from the bottom on a phone)
  const popover = (() => {
    const panel = node('div', 'cd-pop');
    panel.setAttribute('role', 'dialog');
    panel.tabIndex = -1;
    panel.hidden = true;
    const scrim = node('div', 'cd-scrim');
    scrim.hidden = true;
    scrim.addEventListener('click', () => api.close());
    // On a phone the pop-up is the app's shared shelf from the bottom edge: it slides up to open
    // and down to close; between, a swipe on its handle sets how tall it stands.
    if (!document.querySelector(`link[href^="${SLIDE_CSS}"]`)) linkCss(SLIDE_CSS);
    const slide = createShelf({side: 'bottom', panel, home: {panel: {parent: document.body, next: null}}});
    const api = {current: null, anchor: null,
      /** Switch the open pop-up to its Ask tab, with `text` in the box (for buttons such as "Make with AI");
       * false when the app has no Designer. */
      showAsk(text = '', {picture = false} = {}) {
        if (!askInfo || !api.current) return false;
        if (picture) ask.picture(api.current.part, api.current.sub || '');
        if (text) ask.type(api.current.part, api.current.sub || '', text);
        api.tab = 'ask';
        api.refresh(true);
        const field = panel.querySelector('.cd-ask-field');
        field?.focus({preventScroll: true});
        return true;
      },
      mode: 'design', // the footer and the header: Design (their look) or Content (what sits where)
      tab: 'options', // Options (set it by hand) or Ask (tell the Designer)
      layout: {stage: 'idle', cell: '', control: '', only: false},
      open(found, anchor) {
        // The footer and the header are picked whole, wherever in them the click landed.
        const whole = found.part === 'composer' ? 'footer.composer' : found.part === 'header' ? '.chat-panel-head' : '';
        api.current = whole && found.element ? {...found, element: found.element.closest(whole) || found.element} : found;
        api.anchor = anchor;
        const value = [...partPicker.options].find(option => option.value === found.part + '|' + (found.sub || ''))
          || [...partPicker.options].find(option => option.value === found.part + '|');
        partPicker.value = value ? value.value : '';
        api.mode = 'design';
        api.tab = 'options';
        api.layout = {stage: 'idle', cell: '', control: '', only: false};
        if (!panel.isConnected) { document.body.append(scrim, panel); dragOn(panel); }
        api.refresh(true);
        ask.forget(found.part, found.sub || '');
        panel.hidden = false;
        scrim.hidden = true;
        place();
        if (sheet()) slide.open();
        follow(() => api.focus());
        panel.focus({preventScroll: true});
        keepInView();
      },
      // An edit can make the part match a template, or stop matching one: redraw its chips only.
      marks() {
        const old = panel.querySelector('.cd-templates');
        if (!api.current || panel.hidden || !old) return;
        const {part, sub} = api.shown();
        const left = old.querySelector('.cd-template-list')?.scrollLeft || 0;
        const next = templateStrip(part, sub, panel.getAttribute('aria-label') || '');
        old.replaceWith(next);
        const list = next.querySelector('.cd-template-list');
        if (list) list.scrollLeft = left;
      },
      // The save pill comes and goes with the draft; the options keep clear of it.
      settle() {
        if (!api.current) return;
        place();
        clearTimeout(settleTimer);
        settleTimer = setTimeout(() => { place(); keepInView(); }, 220);
      },
      // The element the glow sits on: in Content mode the picked cell or control of the grid.
      focus() {
        if (!api.current) return null;
        if (!board.hidden) return board.querySelector('[data-focus]') || board;
        return api.current.element;
      },
      // The part whose options show: in Content mode, the control picked on the grid.
      shown() {
        if (!api.current) return {part: '', sub: ''};
        if (laying() && api.layout.control) return controlPart(componentOf(api.current.part), api.layout.control);
        return {part: api.current.part, sub: api.current.sub};
      },
      refresh(fresh = false) {
        if (!api.current || (panel.hidden && !fresh) || !web) return;
        drawBoard();
        markGrab();
        const layingOut = laying();
        // The glow follows the grid's picked cell or control, or the part itself.
        if (layingOut || api.current.element) follow(() => api.focus()); else unfollow();
        const control = layingOut ? api.layout.control : '';
        const {part, sub} = api.shown();
        const keep = panel.querySelector('.cd-pop-body')?.scrollTop || 0;
        const open = new Set([...panel.querySelectorAll('details[open]')].map(item => item.dataset.group));
        const bar = BAR_NAMES[componentOf(api.current.part)];
        const title = control ? CONTROL_TITLES[control] || titleOf(control)
          : PARTS[part].title + (sub && part.endsWith('control') ? ': ' + titleOf(sub) : '');
        const hint = control ? 'One control in the ' + bar + '. Back returns to the ' + bar + '’s grid.'
          : layingOut ? 'What sits where in the ' + bar + '. Tap a cell in the sample to add or remove controls, press, hold and drag a control to move it, or tap it to change it.'
            : PARTS[part].hint + gestureHint(part, sub);
        panel.setAttribute('aria-label', title);
        panel.dataset.part = part;
        panel.dataset.mode = LAYOUT_PARTS.has(api.current.part) ? api.mode : '';
        const head = node('div', 'cd-pop-head');
        const titles = node('div', 'cd-pop-titles');
        titles.append(node('h3', 'cd-heading', title), node('p', 'ac-hint', hint));
        if (layingOut) {
          const back = button('‹ Back', () => goBack(), 'btn btn-sm cd-back');
          back.setAttribute('aria-label', control ? 'Back to the ' + bar + '’s grid' : 'Back to the sample chat');
          head.append(back);
        }
        head.append(titles, button('Close', () => api.close(), 'btn btn-sm cd-pop-close'));
        const modes = LAYOUT_PARTS.has(api.current.part) && !control ? modeSwitch(bar) : null;
        const grip = node('button', 'cd-grip');
        grip.type = 'button';
        grip.setAttribute('aria-label', 'Make the options taller or shorter');
        grip.append(node('span', 'cd-grip-line'));
        grip.addEventListener('click', () => { if (dragMoved) return; snap(panel.offsetHeight > lowHeight() + 20 ? lowHeight() : highHeight()); });
        if (layingOut && !control) {
          const scroll = layoutBody();
          panel.replaceChildren(...[grip, head, modes, scroll].filter(Boolean));
          if (!fresh) scroll.scrollTop = keep;
          fit();
          return;
        }
        let groups = partOptions(part, web.inherited, sub, extras());
        if (part === 'frame' && view === 'widget') groups = [...partOptions('window', web.inherited, '', extras()), ...groups];
        groups = groups.map(group => ({...group, options: group.options.filter(option => !option.elsewhere)})).filter(group => group.options.length);
        // What sits where is the Content mode's grid, so the Design mode leaves the row lists out.
        if (LAYOUT_PARTS.has(part)) groups = groups.map(group => ({...group, options: group.options.filter(option => option.spec.kind !== 'slots')}))
          .filter(group => group.options.length);
        const columns = node('div', 'cd-columns');
        columns.append(node('span', 'cd-columns-label', 'Value'));
        const marks = node('div', 'cd-ticks cd-ticks-head');
        for (const layer of ['common', ...PROFILES]) marks.append(Object.assign(node('span', '', PROFILE_TITLES[layer].charAt(0)), {title: PROFILE_TITLES[layer]}));
        columns.append(marks);
        const scroll = node('div', 'cd-pop-body');
        if (askInfo) { scroll.id = 'cd-ask-room'; scroll.setAttribute('role', 'tabpanel'); }
        if (control) scroll.append(controlActions(control));
        if (!groups.length) scroll.append(node('p', 'ac-hint', 'This part has no options of its own: the Theme sets its look.'));
        groups.forEach((group, index) => {
          const section = node('details', 'cd-group');
          section.dataset.group = group.title;
          section.open = fresh ? index === 0 : open.has(group.title);
          section.append(node('summary', 'cd-group-title', group.title + ' (' + group.options.length + ')'));
          section.addEventListener('toggle', () => { if (section.open && !section.dataset.drawn) { section.dataset.drawn = '1'; groupBody(group, section); } });
          if (section.open) { section.dataset.drawn = '1'; groupBody(group, section); }
          scroll.append(section);
        });
        const tabs = askTabs();
        if (api.tab === 'ask') {
          const room = node('div', 'cd-pop-body cd-ask-body');
          room.id = 'cd-ask-room';
          room.setAttribute('role', 'tabpanel');
          room.append(ask.panel(part, sub));
          panel.replaceChildren(...[grip, head, modes, tabs, room].filter(Boolean));
          fit();
          return;
        }
        const strip = templateStrip(part, sub, title);
        // While the Designer works on this part its manual controls rest; "Cancel and edit" frees them at once.
        const locked = ask.locked(part, sub);
        for (const area of [modes, strip, columns, scroll]) if (area) area.inert = locked;
        const busy = locked ? lockNote() : null;
        panel.replaceChildren(...[grip, head, modes, tabs, busy, strip, columns, scroll].filter(Boolean));
        if (!fresh) scroll.scrollTop = keep;
        fit();
      },
      close() {
        clearTimeout(settleTimer);
        api.current = null;
        partPicker.value = '';
        api.mode = 'design';
        drawBoard();
        markGrab();
        if (slide.isOpen()) slide.close({after: () => { if (!api.current) panel.hidden = true; }});
        else panel.hidden = true;
        scrim.hidden = true;
        pill.raise(false);
        unfollow();
        body.style.paddingBottom = '';
        device.style.height = '';
      },
    };
    let settleTimer = 0;
    let sheetHeight = 0; // the height the person last swiped the sheet to; 0 is the low height
    let dragMoved = false;
    const lowHeight = () => Math.round(window.innerHeight * 0.45);
    const highHeight = () => Math.max(lowHeight(), window.innerHeight - 24);
    function snap(height, {animate = true} = {}) {
      sheetHeight = height <= lowHeight() + 20 ? 0 : height;
      panel.classList.toggle('is-animating', animate);
      place();
      setTimeout(() => { panel.classList.remove('is-animating'); keepInView(); }, 240);
    }
    // Fits the whole sample into the room above the sheet, so every change shows as it is made.
    function keepInView() {
      if (!sheet() || panel.hidden) { reveal(api.current?.element); return; }
      const room = window.innerHeight - panel.offsetHeight;
      // The widget's launcher sits under the sample, so with it picked the sample leaves it room too.
      const under = api.current?.part === 'launcher' && launcherSlot.firstElementChild
        ? Math.max(0, launcherSlot.getBoundingClientRect().bottom - device.getBoundingClientRect().bottom) + 12 : 0;
      device.style.height = Math.max(160, room - 24 - under) + 'px';
      const scroller = pageScroller();
      const delta = device.getBoundingClientRect().top - 12;
      if (Math.abs(delta) > 2) scroller.scrollBy({top: delta, behavior: 'smooth'});
      // Once the sample has eased to its new height, the picked message is scrolled into the room left.
      setTimeout(() => reveal(api.current?.element), 230);
    }
    // A swipe on the handle or the title moves the sheet; letting go settles it low or tall, and a
    // swipe down from low closes it.
    function dragOn(element) {
      let start = null;
      element.addEventListener('pointerdown', event => {
        if (!sheet() || !event.target.closest('.cd-grip, .cd-pop-head') || event.target.closest('.cd-pop-head button')) return;
        start = {y: event.clientY, height: element.offsetHeight, time: event.timeStamp, lastY: event.clientY, lastTime: event.timeStamp, speed: 0};
        dragMoved = false;
        element.setPointerCapture?.(event.pointerId);
      });
      element.addEventListener('pointermove', event => {
        if (!start) return;
        const moved = event.clientY - start.y;
        if (Math.abs(moved) > 6) dragMoved = true;
        if (!dragMoved) return;
        const span = Math.max(1, event.timeStamp - start.lastTime);
        start.speed = (event.clientY - start.lastY) / span;
        start.lastY = event.clientY;
        start.lastTime = event.timeStamp;
        element.style.height = Math.max(60, Math.min(highHeight(), start.height - moved)) + 'px';
      });
      const end = event => {
        if (!start) return;
        const {speed, height: from} = start;
        const height = element.offsetHeight;
        const low = lowHeight();
        const high = highHeight();
        start = null;
        if (!dragMoved) return;
        setTimeout(() => { dragMoved = false; }, 0);
        if (height < low * 0.7 || (speed > 0.6 && from <= low + 20)) { api.close(); return; }
        if (speed > 0.4) snap(low);
        else if (speed < -0.4) snap(high);
        else snap(height - low < high - height ? low : high);
      };
      element.addEventListener('pointerup', end);
      element.addEventListener('pointercancel', end);
    }
    // A pop-up that grew past the window's foot (a picked cell, a new mode) moves up to fit.
    function fit() {
      if (!sheet() && !panel.hidden && panel.getBoundingClientRect().bottom > window.innerHeight - 12 - pill.room()) place();
    }
    function place() {
      panel.classList.toggle('is-sheet', sheet());
      if (sheet()) {
        const height = Math.min(sheetHeight || lowHeight(), window.innerHeight - 24);
        Object.assign(panel.style, {left: '', top: '', right: '', bottom: '0', height: height + 'px'});
        // The save pill floats over the sheet's foot; its last options scroll clear of it.
        pill.raise(true);
        panel.style.setProperty('--pill-room', pill.room() + 'px');
        if (api.current && !slide.isOpen()) slide.open();
        panel.dataset.snap = sheetHeight ? 'tall' : 'low';
        // Room under the sample, so the page can scroll any part above the sheet.
        body.style.paddingBottom = height + 'px';
        return;
      }
      // Wider than a phone it is a pop-up beside the click, not a shelf.
      pill.raise(false);
      if (slide.isOpen()) slide.destroy();
      panel.style.height = '';
      body.style.paddingBottom = '';
      // Clear of the save pill, so Save stays in reach while the options are open.
      const below = pill.room();
      panel.style.maxHeight = (window.innerHeight - 24 - below) + 'px';
      const width = Math.min(480, window.innerWidth - 24);
      const height = Math.min(panel.scrollHeight, window.innerHeight - 24 - below);
      const a = api.anchor || {left: 0, right: 0, top: 0, bottom: 0};
      // Beside the sample where there is room, so the part being changed stays in view.
      const room = canvas.getBoundingClientRect();
      let left = room.right + 12;
      if (left + width > window.innerWidth - 12) left = room.left - width - 12;
      // No side of the sample is free: sit over the Theme panel at the right edge, which the
      // part's options stand in for while they are open, so the sample stays in view on the left.
      if (left < 12) left = Math.max(12, window.innerWidth - width - 12);
      const top = Math.max(12, Math.min(a.top - 40, window.innerHeight - height - 12 - below));
      Object.assign(panel.style, {left: left + 'px', top: top + 'px', right: 'auto', bottom: 'auto'});
    }
    function askTabs() {
      if (!askInfo) { api.tab = 'options'; return null; }
      const box = node('div', 'cd-modes cd-ask-tabs');
      box.setAttribute('role', 'tablist');
      box.setAttribute('aria-label', 'Set it by hand or ask the Designer');
      for (const [id, label] of [['options', 'Options'], ['ask', 'Ask']]) {
        const item = button(label, () => {
          if (api.tab === id) return;
          api.tab = id;
          api.refresh(true);
          place();
          if (id === 'ask') panel.querySelector('.cd-ask-field')?.focus({preventScroll: true});
        }, 'cd-tab');
        item.dataset.tab = id;
        item.setAttribute('role', 'tab');
        item.setAttribute('aria-selected', String(api.tab === id));
        item.setAttribute('aria-controls', 'cd-ask-room');
        item.tabIndex = api.tab === id ? 0 : -1;
        item.addEventListener('keydown', event => {
          if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
          event.preventDefault();
          const next = event.key === 'Home' ? 'options' : event.key === 'End' ? 'ask' : id === 'ask' ? 'options' : 'ask';
          box.querySelector(`[data-tab="${next}"]`)?.click();
          panel.querySelector(`.cd-ask-tabs [data-tab="${next}"]`)?.focus();
        });
        box.append(item);
      }
      return box;
    }
    function lockNote() {
      const note = node('div', 'cd-ask-busy');
      note.setAttribute('role', 'status');
      note.append(node('span', '', 'Designer is working…'), button('Cancel and edit', () => ask.cancel(), 'btn btn-sm cd-ask-cancel'));
      return note;
    }
    // ---- Content mode: the footer's or header's grid in the sample, and its cell or control in the shelf
    function laying() { return !!api.current && api.mode === 'content' && LAYOUT_PARTS.has(api.current.part); }
    function modeSwitch(bar) {
      const box = node('div', 'cd-modes');
      box.setAttribute('role', 'radiogroup');
      box.setAttribute('aria-label', 'Change the ' + bar + '’s design or content');
      for (const [id, label] of [['design', 'Design'], ['content', 'Content']]) {
        const item = button(label, () => {
          if (api.mode === id) return;
          api.mode = id;
          api.layout = {...api.layout, cell: '', control: ''};
          api.refresh(true);
          place();
          keepInView();
        }, 'cd-mode');
        item.dataset.mode = id;
        item.setAttribute('role', 'radio');
        item.setAttribute('aria-checked', String(api.mode === id));
        box.append(item);
      }
      return box;
    }
    function goBack() {
      if (api.layout.control) api.layout = {...api.layout, control: ''};
      else { api.mode = 'design'; api.layout = {...api.layout, cell: '', control: ''}; }
      api.refresh(true);
      place();
      keepInView();
    }
    // The layout the sample shows now: the viewed layout's stage of the footer, or its header.
    function layoutNow() {
      const component = componentOf(api.current.part);
      const layer = effective?.components?.[component]?.[view] || {};
      const stage = api.layout.stage;
      const tree = component === 'header' ? layer : (layer[stage] || layer.primary || {});
      return {component, stage, tree, cells: layoutCells(component, tree, view !== 'widget')};
    }
    function editLayout(changes) {
      const {component, stage, cells} = layoutNow();
      writeLayout(draft, effective, web.inherited, {component, view, stage, only: api.layout.only}, cells, changes);
      memory.clear();
      changed();
    }
    const cellName = (component, cell) => {
      const side = {left: 'left', center: 'centre', right: 'right'}[cell.cell];
      if (cell.zone === 'bar') return (component === 'header' ? 'Row ' : 'Composer, row ') + cell.row + ', ' + side;
      return ZONE_TITLES[cell.zone] + ', row ' + cell.row;
    };
    const controlName = id => CONTROL_TITLES[id] || titleOf(id);
    function pickCell(key) {
      api.layout = {...api.layout, cell: key, control: ''};
      api.refresh();
    }
    function pickControl(key, id) {
      api.layout = {...api.layout, cell: key, control: id};
      ask.forget(...Object.values(api.shown()));
      api.refresh(true);
    }
    // Press, hold and drag a placed control to another cell, or to another place in its own cell.
    // A mouse drag starts once the pointer moves; a touch starts after a short hold, so a swipe
    // still scrolls the grid. The click that ends a drag does not pick the control.
    let dragged = false;
    function dragChip(chip, from, id) {
      let start = null;
      let timer = 0;
      let ghost = null;
      let drop = null;
      const begin = event => {
        clearTimeout(timer);
        const box = chip.getBoundingClientRect();
        ghost = chip.cloneNode(true);
        ghost.classList.add('cd-chip-ghost');
        ghost.removeAttribute('data-focus');
        Object.assign(ghost.style, {width: box.width + 'px', left: box.left + 'px', top: box.top + 'px'});
        start.dx = start.x - box.left;
        start.dy = start.y - box.top;
        document.body.append(ghost);
        chip.classList.add('is-dragging');
        board.classList.add('is-dragging');
        dragged = true;
        requestTouchVibration(event);
      };
      const target = (x, y) => {
        const cellEl = document.elementsFromPoint(x, y).map(element => element.closest?.('.cd-cell')).find(element => element && board.contains(element));
        if (!cellEl) return null;
        const key = cellEl.dataset.cell;
        if (id === 'input' && layoutNow().component === 'composer' && cellEl.dataset.zone !== 'bar') return null;
        const others = [...cellEl.querySelectorAll('.cd-chip[data-control]')].filter(item => item !== chip);
        let index = others.findIndex(item => {
          const r = item.getBoundingClientRect();
          return y < r.top || (y <= r.bottom && x < r.left + r.width / 2);
        });
        if (index < 0) index = others.length;
        return {element: cellEl, key, index};
      };
      const move = (x, y) => {
        Object.assign(ghost.style, {left: x - start.dx + 'px', top: y - start.dy + 'px'});
        const next = target(x, y);
        if (drop?.element !== next?.element) drop?.element.classList.remove('is-drop');
        next?.element.classList.add('is-drop');
        drop = next;
      };
      const finish = commit => {
        clearTimeout(timer);
        if (ghost) {
          ghost.remove();
          ghost = null;
          chip.classList.remove('is-dragging');
          board.classList.remove('is-dragging');
          drop?.element.classList.remove('is-drop');
          const to = drop;
          drop = null;
          if (commit && to) {
            const {cells} = layoutNow();
            api.layout = {...api.layout, cell: to.key, control: id};
            editLayout(placeControl(cells, id, to.key, to.index));
            api.refresh();
          }
          // The click that follows the drop is not a pick.
          setTimeout(() => { dragged = false; }, 0);
        }
        start = null;
      };
      chip.addEventListener('pointerdown', event => {
        if (event.button > 0) return;
        start = {x: event.clientX, y: event.clientY, touch: event.pointerType !== 'mouse', id: event.pointerId};
        if (start.touch) timer = setTimeout(() => { if (start) { begin(event); move(start.x, start.y); } }, 280);
      });
      chip.addEventListener('pointermove', event => {
        if (!start || event.pointerId !== start.id) return;
        if (!ghost) {
          const far = Math.hypot(event.clientX - start.x, event.clientY - start.y) > (start.touch ? 8 : 4);
          if (!far) return;
          if (start.touch) { finish(false); return; } // moved before the hold: a scroll
          begin(event);
          chip.setPointerCapture?.(event.pointerId);
        }
        move(event.clientX, event.clientY);
      });
      chip.addEventListener('pointerup', event => { if (start && event.pointerId === start.id) finish(true); });
      chip.addEventListener('pointercancel', () => finish(false));
      // While a touch drag runs, the grid does not scroll and no menu opens.
      chip.addEventListener('touchmove', event => { if (ghost) event.preventDefault(); }, {passive: false});
      chip.addEventListener('contextmenu', event => event.preventDefault());
      chip.addEventListener('keydown', event => { if (event.key === 'Escape' && ghost) { event.stopPropagation(); finish(false); } });
    }
    // The grid where the bar was: bands above and below, the side columns, and the bar's three rows
    // of three cells. Each cell lists its controls; a tap picks the cell, a tap on a control picks it.
    function drawBoard() {
      const on = laying();
      device.classList.toggle('is-laying-out', on);
      device.dataset.layout = on ? componentOf(api.current.part) : '';
      if (!on) { board.hidden = true; board.replaceChildren(); return; }
      const {component, cells} = layoutNow();
      const top = board.scrollTop;
      board.dataset.component = component;
      board.setAttribute('role', 'group');
      board.setAttribute('aria-label', 'The ' + BAR_NAMES[component] + '’s layout');
      const cellView = cell => {
        const box = node('div', 'cd-cell');
        box.dataset.cell = cell.key;
        box.dataset.zone = cell.zone;
        const name = cellName(component, cell);
        box.title = name;
        if (api.layout.cell === cell.key && !api.layout.control) { box.classList.add('is-focus'); box.dataset.focus = ''; }
        box.addEventListener('click', event => { if (!event.target.closest('.cd-chip')) pickCell(cell.key); });
        for (const id of cell.ids) {
          const chip = button(SHORT_NAMES[id] || controlName(id), () => { if (!dragged) pickControl(cell.key, id); }, 'cd-chip');
          chip.dataset.control = id;
          dragChip(chip, cell.key, id);
          chip.setAttribute('aria-label', controlName(id) + ', in ' + name.toLowerCase());
          if (api.layout.control === id && api.layout.cell === cell.key) { chip.classList.add('is-focus'); chip.dataset.focus = ''; }
          box.append(chip);
        }
        const add = button('+', () => pickCell(cell.key), 'cd-chip cd-add');
        add.setAttribute('aria-label', 'Add a control to ' + name.toLowerCase());
        box.append(add);
        return box;
      };
      const zone = (id, label, list, className = 'cd-zone') => {
        const box = node('div', className);
        box.dataset.zone = id;
        box.append(node('span', 'cd-zone-label', label), ...list);
        return box;
      };
      const grid = node('div', 'cd-bar-grid');
      grid.append(...cells.filter(cell => cell.zone === 'bar').map(cellView));
      if (component === 'header') board.replaceChildren(zone('bar', 'Header', [grid]));
      else {
        const of = id => cells.filter(cell => cell.zone === id).map(cellView);
        const middle = node('div', 'cd-mid');
        middle.append(zone('left', 'Left', of('left'), 'cd-zone cd-side'), zone('bar', 'Composer', [grid]), zone('right', 'Right', of('right'), 'cd-zone cd-side'));
        board.replaceChildren(zone('above', 'Above', of('above')), middle, zone('below', 'Below', of('below')));
      }
      // The grid stays clear of the other bar (the header over the footer's grid, and the other way).
      const frame = device.getBoundingClientRect();
      const other = host.querySelector(component === 'header' ? 'footer.composer' : '.chat-panel-head')?.getBoundingClientRect();
      const clear = !other?.height ? 0 : component === 'header' ? frame.bottom - other.top : other.bottom - frame.top;
      board.style.setProperty('--cd-board-clear', Math.max(0, Math.round(clear)) + 'px');
      board.hidden = false;
      board.scrollTop = top;
    }
    // The controls that can be moved but not taken out: their Remove is off and says why.
    function lockRemove(remove, component, id) {
      const why = component === 'composer' && id === 'input' ? 'The message field always stays in the composer rows.'
        : component === 'header' && HEADER_KEPT.includes(id) ? `This button always stays in the header. It shows only when ${id === 'request-help' ? 'staff can be asked for help or have joined' : 'the chat can be shared or has other people in it'}.` : '';
      if (why) Object.assign(remove, {disabled: true, title: why});
    }
    // The shelf in Content mode: the stage, where edits go, and the picked cell's controls.
    function layoutBody() {
      const scroll = node('div', 'cd-pop-body cd-layout-body');
      const {component, stage, tree, cells} = layoutNow();
      if (component === 'composer') {
        const stages = node('div', 'cd-modes cd-stages');
        stages.setAttribute('role', 'radiogroup');
        stages.setAttribute('aria-label', 'Stage');
        for (const [id, label] of STAGES) {
          const item = button(label, () => { api.layout = {...api.layout, stage: id, control: ''}; api.refresh(); }, 'cd-mode');
          item.dataset.stage = id;
          item.setAttribute('role', 'radio');
          item.setAttribute('aria-checked', String(stage === id));
          stages.append(item);
        }
        scroll.append(node('div', 'cd-subhead', 'Stage'), stages, node('p', 'ac-hint cd-stage-hint', STAGE_HINTS[stage]));
      }
      const scope = node('label', 'cd-scope');
      const only = node('input');
      only.type = 'checkbox';
      only.checked = api.layout.only;
      only.addEventListener('change', () => { api.layout = {...api.layout, only: only.checked}; api.refresh(); });
      scope.append(only, node('span', '', 'Only on ' + PROFILE_TITLES[view] + ' (else every layout that has no layout of its own here)'));
      scroll.append(scope);
      const cell = cells.find(item => item.key === api.layout.cell);
      if (!cell) {
        scroll.append(node('p', 'ac-hint', 'Pick a cell in the sample: the bands above and below, the side columns, or one of the composer’s nine cells.'));
        return scroll;
      }
      const name = cellName(component, cell);
      const box = node('section', 'cd-cellbox');
      box.setAttribute('aria-label', name);
      const layer = layoutLayer(draft, web.inherited, component, view, cellPath(component, stage, cell), api.layout.only);
      box.append(node('h4', 'cd-cell-title', name), node('p', 'ac-hint', layer === 'common'
        ? 'Changes here go to every layout that has no layout of its own here.'
        : 'Changes here go to the ' + PROFILE_TITLES[layer] + ' layout only.'));
      const placed = node('ul', 'cd-placed');
      cell.ids.forEach((id, index) => {
        const line = node('li', 'cd-placed-row');
        line.dataset.control = id;
        const earlier = button('‹', () => editLayout(shiftControl(cells, cell.key, id, -1)), 'btn btn-sm cd-shift');
        earlier.setAttribute('aria-label', 'Move ' + controlName(id) + ' earlier');
        earlier.disabled = index === 0;
        const later = button('›', () => editLayout(shiftControl(cells, cell.key, id, 1)), 'btn btn-sm cd-shift');
        later.setAttribute('aria-label', 'Move ' + controlName(id) + ' later');
        later.disabled = index === cell.ids.length - 1;
        const change = button('Change', () => pickControl(cell.key, id));
        change.setAttribute('aria-label', 'Change ' + controlName(id));
        const remove = button('Remove', () => editLayout(removeControl(cells, id)));
        remove.setAttribute('aria-label', 'Remove ' + controlName(id));
        lockRemove(remove, component, id);
        line.append(node('span', 'cd-placed-name', controlName(id)), earlier, later, change, remove);
        placed.append(line);
      });
      if (!cell.ids.length) placed.append(node('li', 'ac-hint cd-placed-empty', 'Nothing here yet.'));
      box.append(placed);
      const adds = node('div', 'cd-addlist');
      adds.setAttribute('aria-label', 'Add to ' + name.toLowerCase());
      for (const id of LAYOUT_IDS[component]) {
        if (cell.ids.includes(id)) continue;
        if (component === 'composer' && id === 'input' && cell.zone !== 'bar') continue;
        const from = cells.find(item => item.ids.includes(id));
        const chip = button('+ ' + controlName(id), () => editLayout(placeControl(cells, id, cell.key)), 'cd-template cd-add-control');
        chip.dataset.control = id;
        chip.title = from ? 'Moves here from ' + cellName(component, from).toLowerCase() : 'Adds it here';
        if (from) chip.classList.add('is-placed');
        adds.append(chip);
      }
      box.append(node('div', 'cd-subhead', 'Add a control'), adds);
      if (cell.zone !== 'bar') box.append(zoneSettings(component, stage, tree, cell));
      scroll.append(box);
      return scroll;
    }
    // A band row's alignment and wrap, or a side column's alignment and fold.
    function zoneSettings(component, stage, tree, cell) {
      const box = node('div', 'cd-zone-settings');
      const band = cell.zone === 'above' || cell.zone === 'below';
      const write = (key, value) => {
        const path = zoneSettingPath(stage, cell, key);
        setAt(draft, [component, layoutLayer(draft, web.inherited, component, view, path, api.layout.only), ...path], value);
        changed();
      };
      const current = key => getAt(tree, zoneSettingPath(stage, cell, key).slice(1));
      const choice = (key, label, options, fallback) => {
        const field = node('label', 'cd-zone-setting');
        const select = node('select', 'ac-input ac-input-sm cd-select');
        select.setAttribute('aria-label', label);
        for (const [value, text] of options) select.append(Object.assign(node('option', '', text), {value}));
        select.value = current(key) ?? fallback;
        select.addEventListener('change', () => write(key, select.value));
        field.append(node('span', '', label), select);
        return field;
      };
      box.append(node('div', 'cd-subhead', band ? 'This row' : 'This column'));
      if (band) {
        box.append(choice('align', 'Align', [['start', 'Start'], ['center', 'Centre'], ['end', 'End']], 'start'),
          choice('wrap', 'When it is full', [['wrap', 'Wrap to a new line'], ['scroll', 'Scroll sideways']], 'wrap'));
      } else {
        box.append(choice('align', 'Align', [['top', 'Top'], ['middle', 'Middle'], ['bottom', 'Bottom']], 'bottom'));
        const fold = node('label', 'cd-scope');
        const input = node('input');
        input.type = 'checkbox';
        input.checked = current('fold') !== false;
        input.addEventListener('change', () => write('fold', input.checked));
        fold.append(input, node('span', '', 'On screens under 600 px wide, fold into the composer’s last row'));
        box.append(fold);
      }
      return box;
    }
    // A control picked on the grid: where it sits, and taking it out.
    function controlActions(id) {
      const box = node('div', 'cd-control-actions');
      const {component, cells} = layoutNow();
      const at = cells.find(cell => cell.key === api.layout.cell) || cells.find(cell => cell.ids.includes(id));
      if (at) box.append(node('span', 'ac-hint', 'In ' + cellName(component, at).toLowerCase() + '.'));
      const remove = button('Remove from the ' + BAR_NAMES[component], () => {
        api.layout = {...api.layout, control: ''};
        editLayout(removeControl(cells, id));
      });
      remove.dataset.action = 'remove-control';
      lockRemove(remove, component, id);
      box.append(remove);
      return box;
    }
    document.addEventListener('keydown', event => { if (event.key === 'Escape' && api.current) api.close(); });
    document.addEventListener('pointerdown', event => {
      if (!api.current || sheet() || panel.contains(event.target) || canvas.contains(event.target) || partPicker.contains(event.target)) return;
      if (event.target.closest?.('.ctl-list, [role="listbox"]')) return;
      api.close();
    }, true);
    window.addEventListener('resize', () => { if (api.current) place(); });
    api.place = place;
    // Leaving the page takes the pop-up with it.
    window.addEventListener('hashchange', () => setTimeout(() => { if (!body.getClientRects().length) api.close(); }, 0));
    window.addEventListener('popstate', () => setTimeout(() => { if (!body.getClientRects().length) api.close(); }, 0));
    return api;
  })();

  // ---- loading: a reload keeps the draft and compares it with the latest saved document
  async function load() {
    status.textContent = '';
    try {
      const first = !web;
      const [next, presets, saved, access, file] = await Promise.all([request(webPath),
        first ? fetch('/config/web/looks.json', {cache: 'no-store'}).then(r => r.json()).catch(() => ({looks: []})) : null,
        first ? import('../../../new-agent/templates.js').then(module => module.loadTemplateOverlays()).catch(() => []) : null,
        request(controlsPath).catch(() => null),
        first ? fetch('/config/web/chat-controls.json', {cache: 'no-store'}).then(r => (r.ok ? r.json() : null)).catch(() => null) : catalogue]);
      catalogue = file;
      // Without them (an older server) the page edits the look only.
      if (catalogue?.controls && access?.effective?.setup) {
        const own = access.overlay || {};
        if (!rights) rightsDraft = structuredClone(own);
        rights = {...access, overlay: own, base: catalogue.agent_setups?.[agentId] || catalogue.default_setup};
        modes.hidden = false;
        showLevel();
      }
      if (presets) looks = presets.looks || [];
      if (saved) chatTemplates = saved;
      if (first) draft = structuredClone(next.overlay || {});
      web = {...next, app: next.inherited, overlay: next.overlay || {}};
      banner.hidden = true;
      showWarnings(web.warnings);
      changed();
      schedulePreview(0);
    } catch (failure) {
      status.textContent = 'This agent’s chat look could not load: ' + failure.message;
    }
  }
  // The Website chat widget page saved a layout or size: the draft moves onto it, so saving the draft does not undo it.
  stage.addEventListener(LAYOUT_SAVED, event => {
    if (!web) return;
    const overlay = event.detail.overlay || {};
    draft = redraft(web.overlay, draft, overlay);
    web = {...event.detail, app: event.detail.inherited, overlay};
    memory.clear();
    changed();
  });
  load();
  return {body};
}
