'use strict';

// The Chat designer page (page.js): the agent's chat look, edited by clicking the chat itself. A sample
// chat (chat/preview, the real chat on a fixed conversation) sits beside the options, which are the
// whole chat's while nothing is picked. A click on any part of it (card, header and its buttons, bubbles, message box, field and buttons, chips,
// panels, the widget's launcher and window) shows every option that part has
// (designer-model.js lists them from the app files and the server's rules). On a phone the options
// are the app's shared shelf (components/shelf) from the bottom edge, closed to its handle until
// the person opens it, and a swipe on its handle moves it between a low height (the sample stays
// in view above it) and a tall one, or closes. Above the sample, the chat style templates (the ones
// the Create agent page offers, web/pages/new-agent/templates/) each replace the whole draft in one pick.
// Each part's options start with the part's templates: App look (none of this agent's own values), then
// each chat style template and each look in config/web/looks.json that paints it, cut to the part.
//
// Each option shows one row per value: Common (and the layouts that follow it) and, once a layout
// is ticked, that layout's own row. Every edit goes into a draft that redraws the sample; the save
// pill sends the draft as one merge patch to the agent's `web` overlay (PATCH /agents/{id}/
// chat-config/web) with the revision the page loaded, and a 409 keeps the draft and offers Reload.
// The agent's welcome (welcome.js) sits under the sample and saves with the same pill.

import { brand } from '../../../shared-assets/brand/brand.js';
import {confirmDialog} from '../../../components/confirm-dialog/confirm-dialog.js';
import {boxText, diffPaths, draftEffective, draftPatch, getAt, isNone, isPair, pickerHex, setAt} from '../../../components/appearance/appearance-model.js';
import {mountSavePill} from '../../../components/save-pill/save-pill.js';
import {createShelf} from '../../../components/shelf/shelf.js';
import {AGENT_FILES, loadChatConfig} from '../../../components/chat-config/chat-config.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {draftFiles} from './appearance.js';
import {imageLibrary, imagePicker, imageThumb} from '../../../components/image-picker/image-picker.js';
import {MAX_LAYERS} from '../../../chat/widget/launcher-look.js';
import {ART_FIELDS, COLOUR_TONES, PARTS, PROFILES, PROFILE_TITLES, colourChoice, freeValue, parseList, parseRadius, parseSpaces, partOf, partOptions,
  resetRow, rowsOf, partAt, setRowValue, themeOptions, tick, titleOf, partTemplates, templateOf, applyTemplate,
  clearPart, chatTemplateOf, asPartSources, STAGES, LAYOUT_IDS, CONTROL_TITLES, HEADER_KEPT, ZONE_TITLES, layoutCells, cellPath, layoutLayer,
  placeControl, removeControl, shiftControl, writeLayout, zoneSettingPath} from './designer-model.js';
import {createConfigList, createSelectRow, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {drawScreen} from './designer-screens.js';
import {createAsk} from './designer-ask.js';
import {matchRequest} from './designer-matcher.js';
import {csrf} from '../../../shell/api.js';
import {destroyCarousels, makeCarousel} from '../../../components/carousel/carousel.js';
import {accepts, dropArrangement, isFixed, levelHas, lookOnly, move, ownArrangement, pickStyle, places, setLevel, step, warehouse, whoHas, withArrange, withWidgetLayout} from './arrangement.js';
import {levelRefusal} from '../visitor-level.js';
import {createWelcome} from './welcome.js';

const CSS = new URL('./designer.css', import.meta.url).href;
const PILL_CSS = '/web/components/save-pill/save-pill.css';
// The app's shared slide-in shelf, which slides the phone sheet up and away.
const SLIDE_CSS = '/web/components/shelf/shelf.css';
const WINDOW_CSS = new URL('../../../chat/widget/window.css', import.meta.url).href;
const VIEWS = [['desktop', 'Desktop'], ['mobile', 'Phone'], ['widget', 'Widget']];
// What opens over the chat, and the box that shows it open in the sample.
const SCREENS = [['sessions', 'Show session list'], ['options', 'Show chat options']];
const COMPONENT_TITLES = {frame: 'Chat card', theme: 'Theme', appearance: 'Appearance', header: 'Header', 'bubble.user': 'Your messages',
  'bubble.agent': 'Agent messages', composer: 'Message box', controls: 'Message box controls', chips: 'Chips',
  'widget.window': 'Widget window', 'widget.launcher': 'Widget launcher', styles: 'Style'};
// The parts the drop-down over the sample offers, for keyboards and for parts that are hard to hit.
const PART_LIST = [['frame', ''], ['header', ''], ['header-control', 'session-title'], ['sessions', ''], ['bubble-agent', ''], ['bubble-user', ''],
  ['panels', ''], ['chips', ''], ['composer', ''], ['field', ''], ['composer-control', 'send'], ['options', ''], ['launcher', ''], ['window', '']];
const PLACE_NAMES = {header: 'the header', composer: 'the message box', options: 'Chat options'};
const phone = () => window.matchMedia('(max-width: 800px)').matches;
const BESIDE = 676; // the sample's and the options' least widths with the gap (designer.css .cd-layout)
// These parts have two modes: Design (their look) and Content (which controls they have). The footer's and the
// header's Content is a grid in the sample; the others' is a list in the panel. The session list has only Content.
const LAYOUT_PARTS = new Set(['composer', 'header']);
const CONTENT_AREAS = {'bubble-user': 'mine', 'bubble-agent': 'replies', launcher: 'launcher', sessions: 'sessions', options: 'options'};
const BAR_NAMES = {composer: 'footer', header: 'header'};
const MODE_NAMES = {...BAR_NAMES, 'bubble-user': 'messages', 'bubble-agent': 'messages', launcher: 'launcher', options: 'panel'};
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

export function renderChatDesigner(body, request, {agentId, canManage, levels = null, identity = () => null, designer = null, composerAgent = ''}) {
  body.dataset.chatDesigner = agentId;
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
  // The options are a sheet from the bottom on a phone, and wherever the page's column is too narrow for them beside the sample.
  const sheet = () => phone() || (layout.clientWidth > 0 && layout.clientWidth < BESIDE);
  // Beside the sample: the options panel, for the picked part or, with nothing picked, the whole chat.
  const side = node('aside', 'cd-options-column');
  side.setAttribute('aria-label', 'Options');
  const preview = node('section', 'cd-preview');
  preview.setAttribute('aria-label', 'Sample chat');
  layout.append(preview, side);
  body.append(banner, status, layout, warnings);

  let web = null; // the saved document: overlay, inherited, effective, revision
  let draft = {}; // the overlay as edited here
  let catalogue = null; // config/web/chat-controls.json
  let rights = null; // the saved `controls` document
  let rightsDraft = {}; // its overlay as edited here: {setup, who}
  const setupOf = () => rightsDraft.setup || rights?.base || 'standard';
  // The app's values with the chosen setup's own arrangement under the agent's.
  const settle = () => { web.inherited = withArrange(web.app, catalogue?.setups?.[setupOf()]?.arrange); };
  // The member level being edited: the top one places the controls, a lower one shows or hides them for itself.
  const ladder = levels?.order?.length ? levels.order : ['operator', 'member', 'visitor'];
  let level = ladder[0];
  const isTop = () => level === ladder[0];
  const record = () => ({setup: setupOf(), who: {...(rightsDraft.who || {})}});
  const hasControl = key => !rights || levelHas(catalogue, record(), ladder, level, key);
  let effective = null; // the draft resolved over the app's values
  let looks = [];
  let chatTemplates = []; // web/pages/new-agent/templates: {id, name, description, overlay}
  let startedFrom = ''; // the template the draft was last set from, named while the draft differs from it
  // Every key a template or a look sets is an option, so a part can be built to any of them.
  const extras = () => [...chatTemplates.map(template => template.overlay), ...looks.map(look => look.patch)];
  let view = phone() ? 'mobile' : 'desktop';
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
    showChanges();
    drawTemplates();
    drawPresets();
    if (redraw) popover.refresh(); else popover.marks();
    popover.settle();
    schedulePreview();
  }
  // The save pill lists the look's, the controls' and the welcome's waiting edits together.
  function showChanges() {
    const rightsChanges = rights ? diffPaths(rights.overlay, rightsDraft).map(path => ({label: rightsLabel(path),
      undo: async () => { setAt(rightsDraft, path, getAt(rights.overlay, path)); changed(); }})) : [];
    const lookChanges = web ? diffPaths(web.overlay, draft).map(path => ({label: titled(path),
      undo: async () => { setAt(draft, path, getAt(web.overlay, path)); memory.clear(); changed(); }})) : [];
    pill.set({changes: [...rightsChanges, ...lookChanges,
      ...(welcome?.changes() || []).map(({label, undo}) => ({label: 'Welcome › ' + label, undo: async () => undo()}))]});
  }
  // The welcome card under the sample: its edits wait for the same pill.
  let welcome = null;
  createWelcome(body, request, {agentId, changed: () => showChanges()}).then(part => { welcome = part; });
  const pill = mountSavePill(body, {
    leavePrompt: 'The chat designer has unsaved changes. Leave it?',
    async onReset() {
      welcome?.reset();
      if (!web) return;
      draft = structuredClone(web.overlay);
      rightsDraft = structuredClone(rights?.overlay || {});
      memory.clear();
      changed();
    },
    async onSave() {
      welcome?.collect();
      await saveLook();
      await welcome?.save();
      showChanges();
      status.textContent = 'Saved for this agent.';
    },
  });
  async function saveLook() {
    try {
      if (rights && diffPaths(rights.overlay, rightsDraft).length) {
        const saved = await request(controlsPath, 'PATCH', {patch: draftPatch(rights.overlay, rightsDraft), expected_revision: rights.revision});
        rights = {...rights, overlay: saved.overlay || {}, revision: saved.revision};
        rightsDraft = structuredClone(rights.overlay);
      }
      if (web && diffPaths(web.overlay, draft).length) {
        web = await request(webPath, 'PATCH', {patch: draftPatch(web.overlay, draft), expected_revision: web.revision});
        web.app = web.inherited;
      }
      if (!web) return;
      draft = structuredClone(web.overlay);
      banner.hidden = true;
      showWarnings(web.warnings);
      changed();
    } catch (failure) {
      if (failure.status === 409) { banner.hidden = false; throw Error('This agent’s chat look changed elsewhere: reload, then save again.'); }
      throw failure;
    }
  }
  const isCard = part => part === 'frame' || part === 'window';
  // The message box by the click: requests to the app's Designer agent, laid over this draft (designer-ask.js).
  const ask = createAsk({request, agentId, composerAgent, parts: PARTS,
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
    match(part, sub, text) {
      const find = groups => matchRequest(text, {part, sub, groups, now: option => getAt(effective?.components?.[option.component]?.common || {}, option.path)});
      const found = find(partOptions(part, web.inherited, sub, extras()));
      // The card's panel also holds the whole chat's options: what no card option answers is looked for there.
      return isCard(part) && found.kind === 'hand_over' && found.reason === 'no candidate' ? find(themeOptions(web.inherited, extras())) : found;
    },
    designer: () => askInfo?.available === true,
  });
  // GET /designer: {available, matcher, unlock_seconds}. The message box shows when either the Designer takes requests or
  // the page's matcher may run (every signed-in non-guest); without both there is none.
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
      const commit = value => { setRowValue(option, row, value, draft); changed({redraw: false}); rerender(); };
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
    return wrap;
  }

  // ---- which control sits in which row and cell: three rows of Left, Centre and Right, each a
  // comma list of control ids. The header keeps a list of rows, the message box numbered rows.
  const HEADER_IDS = ['agent-name', 'agent-avatar', 'session-title', 'session-button', 'share', 'request-help', 'people', 'sidebar', 'window-grip', 'window-minimize',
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

  // ---- the sample chat
  const toolbar = node('div', 'cd-toolbar');
  const views = node('div', 'cd-views');
  views.setAttribute('role', 'radiogroup');
  views.setAttribute('aria-label', 'Layout');
  const viewButtons = VIEWS.map(([id, label]) => {
    const item = button(label, () => { view = id; paintViews(); popover.close(); if (screen) pendingPick = {part: screen, sub: ''}; schedulePreview(0); }, 'cd-view');
    item.dataset.view = id;
    item.setAttribute('role', 'radio');
    return item;
  });
  // What the chat opens over itself, shown open in the sample while its box is ticked: one at a time.
  let screen = '';
  const screenTicks = SCREENS.map(([id, label]) => {
    const tick = node('label', 'cd-screen-tick');
    const input = node('input');
    input.type = 'checkbox';
    input.dataset.screen = id;
    input.disabled = true; // until the controls document has loaded
    input.addEventListener('click', event => requestTouchVibration(event));
    input.addEventListener('change', () => {
      if (input.checked) { pickFromList(id, ''); return; }
      showScreen('');
      popover.close();
    });
    tick.append(input, node('span', '', label));
    return tick;
  });
  function showScreen(id) {
    screen = id;
    for (const tick of screenTicks) tick.firstChild.checked = tick.firstChild.dataset.screen === id;
    paintScreen();
  }
  function paintScreen() {
    const old = host.querySelector('.cd-screen');
    const surface = host.querySelector('.chat-surface');
    const top = old?.querySelector('[data-screen-scroll]')?.scrollTop || 0;
    old?.remove();
    if (!screen || !rights || !surface) return;
    const shown = Object.fromEntries(places(effective, view, 'idle').filter(place => ['menu', 'swipe', 'options'].includes(place.key))
      .map(place => [place.key, place.ids.filter(id => hasControl(place.group + '.' + id))
        .map(id => ({id, title: catalogue.controls[place.group]?.[id]?.title || titleOf(id)}))]));
    const sheetUp = view === 'mobile' && getAt(effective.components.controls?.[view], ['controls', 'chat-options', 'phone_surface']) !== 'popover';
    const next = drawScreen(screen, {shown, agent: meta(), sheet: sheetUp});
    surface.append(next);
    window.lucide?.createIcons?.();
    if (screen === 'options' && !sheetUp) {
      // Over its button, as the chat opens it; with no button there, over the message box.
      const box = surface.getBoundingClientRect();
      const from = [...surface.querySelectorAll('[data-composer-control="chat-options"], footer.composer')].find(item => item.getClientRects().length)?.getBoundingClientRect();
      const panel = next.querySelector('.popover');
      panel.style.left = Math.max(12, Math.min((from?.left ?? box.left) - box.left, box.width - panel.offsetWidth - 12)) + 'px';
      const bottom = Math.max(12, box.bottom - (from?.top ?? box.bottom) + 8);
      panel.style.bottom = bottom + 'px';
      panel.style.maxHeight = `calc(100% - ${bottom + 12}px)`; // the sample's height changes as the phone's sheet moves
    }
    const scroller = next.querySelector('[data-screen-scroll]');
    if (scroller) scroller.scrollTop = top;
  }
  // The part a press on the open list or panel picks: one of its actions, or all of it.
  const onScreen = target => {
    const area = screen && target.closest?.('.cd-screen');
    if (!area) return null;
    const item = target.closest('[data-screen-item]');
    if (item) return {part: screen, sub: item.dataset.screenItem, element: item};
    const element = target.closest('[data-screen-body]');
    return element ? {part: screen, sub: '', element} : {part: '', sub: '', element: null};
  };
  const paintViews = () => {
    for (const item of viewButtons) item.setAttribute('aria-checked', String(item.dataset.view === view));
    canvas.dataset.view = view;
  };
  views.append(...viewButtons);
  // A drop-down of the parts: picking one brings it into view, lights it and opens its options,
  // as a press on it in the sample would.
  const partLabel = (part, sub) => PARTS[part].title + (sub && part.endsWith('control') ? ': ' + titleOf(sub) : '');
  const pickers = createConfigList(toolbar, {label: 'Template, controls and component'});
  // The whole-chat templates (the ones Identity → Profile offers): one pick replaces the draft.
  const templateChoices = () => [{id: 'default', name: `${brand.name} default`, overlay: {}}, ...chatTemplates];
  const templatePicker = createSelectRow(pickers, {title: 'Start with template'}).control;
  templatePicker.classList.add('cd-template-select');
  templatePicker.addEventListener('change', () => {
    const template = templateChoices().find(item => item.id === templatePicker.value);
    if (!template) return;
    // A style brings its own layout; controls this agent arranged itself stay where they are.
    draft = pickStyle(template.overlay, draft, chatTemplates.map(item => item.overlay));
    startedFrom = template.id;
    memory.clear();
    changed();
  });
  // The ready-made control setups: which controls there are and who has them.
  const presetRow = createSelectRow(pickers, {title: 'Start with controls preset'});
  const presetPicker = presetRow.control;
  presetPicker.classList.add('cd-preset-select');
  presetRow.row.hidden = true;
  presetPicker.addEventListener('change', async () => {
    const id = presetPicker.value;
    const setup = catalogue.setups[id];
    if (!setup) return;
    const placed = Object.keys(rightsDraft.who || {}).length || JSON.stringify(dropArrangement(draft)) !== JSON.stringify(draft);
    if (placed && !await confirmDialog({title: 'Use “' + setup.title + '”?', text: 'It replaces where this agent’s controls sit and who sees them. The style stays.', approveLabel: 'Use preset'})) {
      drawPresets();
      return;
    }
    rightsDraft = {setup: id};
    draft = dropArrangement(draft);
    memory.clear();
    changed();
  });
  const partRow = createSelectRow(pickers, {title: 'Select a component',
    options: [['', 'Whole chat'], ...PART_LIST.map(([part, sub]) => [part + '|' + sub, partLabel(part, sub)])]});
  const partPicker = partRow.control;
  partPicker.classList.add('cd-part-select');
  partPicker.addEventListener('change', () => {
    if (!partPicker.value) { popover.close(); return; }
    const [part, sub] = partPicker.value.split('|');
    pickFromList(part, sub);
  });
  const tops = node('div', 'cd-tops');
  const screenBox = node('div', 'cd-screen-ticks');
  screenBox.setAttribute('role', 'group');
  screenBox.setAttribute('aria-label', 'Show open in the sample');
  screenBox.append(...screenTicks);
  tops.append(views, screenBox);
  toolbar.prepend(tops);
  const sessionsOption = [...partPicker.options].find(option => option.value === 'sessions|');
  sessionsOption.remove(); // back once the controls document has loaded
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
      case 'sessions':
      case 'options': {
        const area = screen === part ? host.querySelector('.cd-screen') : null;
        return area && ((sub && area.querySelector(`[data-screen-item="${sub}"]`)) || area.querySelector('[data-screen-body]'));
      }
      default: return null;
    }
  }
  // The widget's window and launcher show only in the Widget layout, so picking one switches to it
  // and opens the part once the sample has drawn.
  let pendingPick = null;
  function pickFromList(part, sub) {
    pendingPick = null; // a newer pick wins over one that waits for the sample
    // The session list and Chat options open over the sample; every other part is under them.
    const needs = SCREENS.some(([id]) => id === part) ? part : '';
    if (needs !== screen) showScreen(needs);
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
      // What opens over the chat is shown with the whole sample, so the composer has room under it.
      const box = (needs ? device : element).getBoundingClientRect();
      const view = scroller === document.scrollingElement ? {top: 0, bottom: window.innerHeight} : scroller.getBoundingClientRect();
      // The save pill floats over the end of the page.
      const end = Math.min(view.bottom, window.innerHeight - pill.room());
      if (box.top < view.top + 12 || box.bottom > end - 12) scroller.scrollBy({top: box.top - view.top - Math.max(12, (view.bottom - view.top - box.height) / 3)});
    }
    popover.open({part, sub, element, listed: true}, (element || partPicker).getBoundingClientRect());
  }
  paintViews();

  // Whether a point is on the sample chat: its card, or the widget's launcher with its bubbles. The room beside and
  // under them belongs to no part.
  const onSample = (x, y) => [host.querySelector('.chat-surface') || device, ...launcherSlot.querySelectorAll('*')].some(item => {
    const box = item.getBoundingClientRect();
    return box.width > 0 && x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;
  });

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
    const keyed = event.detail === 0;
    if (!keyed && !onSample(event.clientX, event.clientY)) { popover.close(); return; } // a click away
    requestTouchVibration(event);
    const over = onScreen(event.target);
    if (over && !over.part) { popover.close(); return; } // the dimmed chat behind it
    const found = over || wholeFirst((keyed ? partOf(event.target) : partAt(canvas, event.clientX, event.clientY, event.target)) || {part: view === 'widget' ? 'window' : 'frame', sub: '', element: device});
    const at = keyed ? (found.element || event.target).getBoundingClientRect() : {left: event.clientX, right: event.clientX, top: event.clientY, bottom: event.clientY};
    // A second press on the picked part lets it go.
    if (popover.holds(found)) { popover.close(); return; }
    popover.open(found, at);
  }, {capture: true});
  canvas.addEventListener('pointermove', event => {
    if (event.pointerType !== 'mouse' || gesture) return;
    if (board.contains(event.target) || event.target.closest?.('.cd-edge') || edgeGesture) { hover.hidden = true; return; }
    const over = onScreen(event.target);
    const found = over || !onSample(event.clientX, event.clientY) ? over : wholeFirst(partAt(canvas, event.clientX, event.clientY, event.target));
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
    if (!web || !part || !PARTS[part] || SCREENS.some(([id]) => id === part)) return {margin: null, padding: null, size: []};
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
    popover.reveal();
    const group = partOptions(popover.current.part, web.inherited, popover.current.sub, extras())
      .find(item => item.options.some(entry => entry.id === option.id))
      || (isCard(popover.current.part) && view === 'widget'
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
  const meta = () => ({name: identity()?.name || agentId, avatar_color: identity()?.avatar_color || '', avatar_image: identity()?.avatar_image || ''});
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
    const {mountSample} = await import('../../../chat/preview/preview.js');
    cardLook = null;
    await mountSample(host, view, {agentId, meta: meta(), docs});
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
    paintScreen();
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
    popover.settle();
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
    const {createChatLauncher, createLauncherBubbles, themedProfile} = await import('../../../chat/widget/window.js');
    const light = document.body.classList.contains('light-mode');
    launcher = createChatLauncher({agent: meta(), profile: themedProfile(docs('widget')['chat-widget.json'] || {}, light),
      storageKey: 'webagent.designer.launcher'});
    launcherSlot.append(launcher.element);
    bubbles = createLauncherBubbles(launcher);
    showSample();
  }

  // ---- the whole-chat template in use, in the row above the sample
  function drawTemplates() {
    if (!web) return;
    const current = chatTemplateOf(lookOnly(draft), chatTemplates.map(template => ({...template, overlay: lookOnly(template.overlay)})));
    if (current !== 'custom') startedFrom = current;
    const base = templateChoices().find(template => template.id === startedFrom);
    const options = templateChoices().map(template => new Option(template.name, template.id));
    if (current === 'custom') options.unshift(new Option(base ? base.name + ' (changed)' : 'Custom', 'custom'));
    templatePicker.replaceChildren(...options);
    templatePicker.value = current;
  }

  // ---- controls: the setups
  const rightsLabel = path => {
    if (path[0] === 'setup') return 'Controls preset';
    const [group, id] = String(path[1] || '').split('.');
    const lowest = getAt(rightsDraft, path);
    return (catalogue.controls?.[group]?.[id]?.title || id) + ': ' + (lowest ? levelName(lowest) + ' and up' : 'as in the preset');
  };
  const levelName = id => levels?.levels?.[id]?.name || titleOf(id);
  // One change to where controls sit or who has them, on the draft.
  function editControls(change) {
    const state = {effective, inherited: web.inherited, record: record()};
    const before = state.record.who;
    change(state);
    if (state.record.who !== before) {
      // A choice that says what the setup says is not a change.
      const plain = {setup: state.record.setup, who: {}};
      const who = Object.fromEntries(Object.entries(state.record.who).filter(([key, lowest]) => whoHas(catalogue, plain, key) !== lowest));
      if (Object.keys(who).length) rightsDraft.who = who; else delete rightsDraft.who;
    }
    changed();
  }
  function showLevels() {
    pill.setLevel({levels: ladder.map(id => ({id, name: levelName(id), refusal: () => levelRefusal(agentId, identity(), id, levelName(id))})), value: level,
      onChange(id) { level = id; popover.changeLevel(); schedulePreview(0); }});
  }
  // The sample as the edited level sees it.
  function applyLevel() {
    for (const element of host.querySelectorAll('[data-composer-control], [data-chat-control]')) {
      if (!hasControl('chat.' + (element.dataset.composerControl || element.dataset.chatControl))) element.hidden = true;
    }
    for (const element of host.querySelectorAll('[data-gutter-control]')) {
      const group = element.closest('.bubble-row-user') ? 'mine' : 'replies';
      if (!hasControl(group + '.' + element.dataset.gutterControl)) element.hidden = true;
    }
    for (const element of launcherSlot.querySelectorAll('[data-corner-type]')) element.style.display = hasControl('launcher.' + element.dataset.cornerType) ? '' : 'none';
  }
  // The sample draws its messages in its own time and again as it runs, so each drawing is brought to the level.
  const redrawn = new MutationObserver(() => { applyLevel(); popover.showButtons(); });
  for (const place of [host, launcherSlot]) redrawn.observe(place, {childList: true, subtree: true});
  // ---- the controls preset in use, in the row above the sample
  function drawPresets() {
    presetRow.row.hidden = !rights;
    if (!rights) return;
    const options = Object.entries(catalogue.setups).map(([id, setup]) => new Option(setup.title, id));
    // A template's own arrangement is not the agent's change.
    const own = Object.keys(rightsDraft.who || {}).length > 0 || ownArrangement(draft, chatTemplates.map(item => item.overlay));
    if (own) options.unshift(new Option((catalogue.setups[setupOf()]?.title || 'Custom') + ' (changed)', 'custom'));
    presetPicker.replaceChildren(...options);
    presetPicker.value = own ? 'custom' : setupOf();
  }
  // ---- a part's templates: the app's look, or a template or look cut to this part
  // Puts a redrawn strip back where it was scrolled, or a new one at its chosen chip.
  function settleStrip(strip, left) {
    const list = strip?.querySelector('.cd-template-list');
    const chosen = list?.querySelector('[aria-checked="true"], .cd-template-custom');
    if (!list) return;
    if (left !== undefined) list.scrollLeft = left;
    else if (chosen) list.scrollLeft = chosen.offsetLeft - list.offsetLeft - (list.clientWidth - chosen.offsetWidth) / 2;
  }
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
    makeCarousel(chips);
    if (!templates.length) strip.append(node('p', 'ac-hint cd-templates-hint', 'No template changes this part yet; the whole chat’s options still apply.'));
    return strip;
  }

  // ---- the options panel (a sheet from the bottom on a phone) and the composer at the click
  const popover = (() => {
    // Always open while the page shows: the picked part's options, or the whole chat's.
    const panel = node('div', 'cd-pop');
    panel.setAttribute('role', 'region');
    panel.tabIndex = -1;
    panel.hidden = true;
    // The composer by the click: the message box alone, with its answer and follow-ups as chips above it.
    const askBox = node('div', 'cd-composer');
    askBox.setAttribute('role', 'group');
    askBox.hidden = true;
    // On a phone the pop-up is the app's shared shelf from the bottom edge: it slides up to open
    // and down to close; between, a swipe on its handle sets how tall it stands.
    if (!document.querySelector(`link[href^="${SLIDE_CSS}"]`)) linkCss(SLIDE_CSS);
    const slide = createShelf({side: 'bottom', panel, home: {panel: {parent: document.body, next: null}}});
    const api = {current: null, anchor: null,
      /** Puts `text` in the composer (for buttons such as "Make with AI");
       * false when the app has no Designer. */
      showAsk(text = '', {picture = false} = {}) {
        if (!askInfo) return false;
        // With nothing picked the options are the whole chat's, so the box opens for the chat card.
        if (!api.current) api.open({part: 'frame', sub: '', element: elementOf('frame'), listed: true}, canvas.getBoundingClientRect());
        if (picture) ask.picture(api.current.part, api.current.sub || '');
        if (text) ask.type(api.current.part, api.current.sub || '', text);
        api.refresh();
        ask.composer.focus();
        return true;
      },
      mode: 'design', // the footer and the header: Design (their look) or Content (what sits where)
      layout: {stage: 'idle', cell: '', control: '', only: false},
      open(found, anchor) {
        // The footer and the header are picked whole, wherever in them the click landed.
        const whole = found.part === 'composer' ? 'footer.composer' : found.part === 'header' ? '.chat-panel-head' : '';
        api.current = whole && found.element ? {...found, element: found.element.closest(whole) || found.element} : found;
        api.anchor = anchor;
        const like = {'bubble-agent': '.bubble-agent', 'bubble-user': '.bubble-user'}[found.part];
        const nth = like && found.element ? [...host.querySelectorAll(like)].indexOf(found.element) : -1;
        Object.assign(api.current, {like, nth});
        api.spot = null;
        const value = [...partPicker.options].find(option => option.value === found.part + '|' + (found.sub || ''))
          || [...partPicker.options].find(option => option.value === found.part + '|');
        partPicker.value = value ? value.value : '';
        api.mode = found.part === 'sessions' || (found.part === 'options' && rights) ? 'content' : 'design';
        api.layout = {stage: 'idle', cell: '', control: '', only: false};
        attach();
        // On a phone the composer alone opens, over the folded sheet; the person opens that to edit the options.
        if (phone()) folded = true;
        panel.hidden = false;
        api.refresh(true);
        ask.forget(found.part, found.sub || '');
        settleStrip(panel);
        place();
        follow(() => api.focus());
        panel.focus({preventScroll: true});
        // A keyboard is at hand on a desktop; on a phone it would cover the sample, so the person taps the box.
        if (askInfo && fine.matches) ask.composer.focus();
        keepInView();
      },
      // An edit can make the part match a template, or stop matching one: redraw its chips only.
      marks() {
        const old = panel.querySelector('.cd-templates');
        if (panel.hidden || !old) return;
        const {part, sub} = api.shown();
        const left = old.querySelector('.cd-template-list')?.scrollLeft || 0;
        const next = templateStrip(part, sub, panel.getAttribute('aria-label') || '');
        destroyCarousels(old);
        old.replaceWith(next);
        settleStrip(next, left);
      },
      // The save pill comes and goes with the draft; the options keep clear of it.
      settle() {
        if (!api.sync()) return;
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
      // Where the picked part is in the sample now, also after a redraw drew another copy of a message.
      where() {
        const now = api.current;
        if (!now || now.element?.isConnected) return now?.element;
        return now.nth >= 0 ? host.querySelectorAll(now.like)[now.nth] : null;
      },
      // Whether `found` is the picked part itself: of several alike (messages, panels), that very one.
      holds(found) {
        const now = api.current;
        if (!now || now.part !== found.part || (now.sub || '') !== (found.sub || '')) return false;
        return !['bubble-agent', 'bubble-user', 'panels'].includes(now.part) || api.where() === found.element;
      },
      // The part's design options, open, for an edge pressed in the sample.
      reveal() {
        if (api.mode !== 'design') { api.mode = 'design'; api.refresh(true); }
        if (sheet() && folded) snap(lowHeight());
      },
      // The part whose options show: in Content mode, the control picked on the grid.
      shown() {
        if (!api.current) return {part: 'frame', sub: ''};
        if (laying() && api.layout.control) return controlPart(componentOf(api.current.part), api.layout.control);
        return {part: api.current.part, sub: api.current.sub};
      },
      refresh(fresh = false) {
        if ((panel.hidden && !fresh) || !web) return;
        drawBoard();
        markGrab();
        const layingOut = laying();
        // The glow follows the grid's picked cell or control, or the part itself.
        if (layingOut || api.current?.element) follow(() => api.focus()); else unfollow();
        const control = layingOut ? api.layout.control : '';
        const {part, sub} = api.shown();
        // The card and nothing picked show the same panel; going between them keeps its place and its open sections.
        const whole = isCard(part);
        const again = whole && 'whole' in panel.dataset;
        if (whole) panel.dataset.whole = ''; else delete panel.dataset.whole;
        const keep = panel.querySelector('.cd-pop-body')?.scrollTop || 0;
        const open = new Set([...panel.querySelectorAll('details[open]')].map(item => item.dataset.group));
        const bar = BAR_NAMES[componentOf(part)];
        const name = control ? CONTROL_TITLES[control] || titleOf(control)
          : PARTS[part].title + (sub && part.endsWith('control') ? ': ' + titleOf(sub) : '');
        const title = whole ? 'Whole chat' : name;
        panel.setAttribute('aria-label', title);
        panel.dataset.part = part;
        panel.dataset.mode = hasContent(api.current?.part) ? api.mode : '';
        const head = node('div', 'cd-pop-head');
        const titles = node('div', 'cd-pop-titles');
        titles.append(node('h3', 'cd-heading', title));
        if (layingOut) {
          const back = button('‹ Back', () => goBack(), 'btn btn-sm cd-back');
          back.setAttribute('aria-label', control ? 'Back to the ' + bar + '’s grid' : 'Back to the sample chat');
          head.append(back);
        }
        head.append(titles);
        if (api.current) drawComposer(part, sub, name);
        const modes = hasContent(api.current?.part) && part !== 'sessions' && !control ? modeSwitch(MODE_NAMES[api.current.part]) : null;
        const grip = node('button', 'cd-grip');
        grip.type = 'button';
        grip.setAttribute('aria-label', 'Make the options taller or shorter');
        grip.append(node('span', 'cd-grip-line'));
        grip.addEventListener('click', () => { if (dragMoved) return; snap(folded || panel.offsetHeight > lowHeight() + 20 ? lowHeight() : highHeight()); });
        api.showButtons();
        const listing = !layingOut && api.current && api.mode === 'content';
        if (listing || (layingOut && !control)) {
          const scroll = listing ? controlsBody(part) : layoutBody();
          const resting = ask.locked(part, sub);
          for (const area of [modes, scroll]) if (area) area.inert = resting;
          // The pressed button is drawn anew: the keyboard stays on it.
          const pressed = panel.contains(document.activeElement) ? document.activeElement.getAttribute('aria-label') : '';
          destroyCarousels(panel);
          panel.replaceChildren(...[grip, head, modes, scroll].filter(Boolean));
          if (pressed && !fresh) [...panel.querySelectorAll('button[aria-label]')].find(item => item.getAttribute('aria-label') === pressed)?.focus({preventScroll: true});
          if (!fresh) scroll.scrollTop = keep;
          fit();
          // The action pressed in the sample is lit in the list, and in view.
          const lit = fresh && scroll.querySelector('.is-lit');
          if (lit) scroll.scrollTop += lit.getBoundingClientRect().top - scroll.getBoundingClientRect().top - Math.max(12, (scroll.clientHeight - lit.offsetHeight) / 2);
          return;
        }
        let groups = partOptions(part, web.inherited, sub, extras());
        if (whole) groups = cardGroups();
        groups = groups.map(group => ({...group, options: group.options.filter(option => !option.elsewhere)})).filter(group => group.options.length);
        // Which button a corner has is the launcher's Content.
        if (part === 'launcher' && rights) groups = groups.map(group => ({...group, options: group.options.filter(option => !/corner_buttons\.\w+\.(type|icon|tooltip|enabled)$/.test(option.id))}))
          .filter(group => group.options.length);
        // What sits where is the Content mode's grid, so the Design mode leaves the row lists out.
        if (LAYOUT_PARTS.has(part)) groups = groups.map(group => ({...group, options: group.options.filter(option => option.spec.kind !== 'slots')}))
          .filter(group => group.options.length);
        const columns = node('div', 'cd-columns');
        columns.append(node('span', 'cd-columns-label', 'Value'));
        const marks = node('div', 'cd-ticks cd-ticks-head');
        for (const layer of ['common', ...PROFILES]) marks.append(Object.assign(node('span', '', PROFILE_TITLES[layer].charAt(0)), {title: PROFILE_TITLES[layer]}));
        columns.append(marks);
        const scroll = node('div', 'cd-pop-body');
        if (control) scroll.append(controlActions(control));
        if (!groups.length) scroll.append(node('p', 'ac-hint', 'This part has no options of its own: the whole chat’s options set its look.'));
        const addGroup = (group, index) => {
          const section = node('details', 'cd-group');
          section.dataset.group = group.title;
          section.open = fresh && !again ? index === 0 : open.has(group.title);
          section.append(node('summary', 'cd-group-title', group.title + ' (' + group.options.length + ')'));
          section.addEventListener('toggle', () => { if (section.open && !section.dataset.drawn) { section.dataset.drawn = '1'; groupBody(group, section); } });
          if (section.open) { section.dataset.drawn = '1'; groupBody(group, section); }
          scroll.append(section);
        };
        const strip = templateStrip(part, sub, name);
        let cardHeading = null;
        if (whole) {
          // What every part starts from, then the card's own.
          scroll.append(node('h4', 'cd-scope-title', 'Everywhere'));
          themeOptions(web.inherited, extras()).forEach(addGroup);
          cardHeading = node('h4', 'cd-scope-title', 'The card itself');
          scroll.append(cardHeading, strip);
          groups.forEach(group => addGroup(group, -1));
        } else groups.forEach(addGroup);
        const slid = fresh && !again ? undefined : panel.querySelector('.cd-template-list')?.scrollLeft;
        // While the Designer works on this part its manual controls rest; Stop frees them at once.
        const locked = ask.locked(part, sub);
        for (const area of [modes, strip, columns, scroll]) if (area) area.inert = locked;
        destroyCarousels(panel);
        panel.replaceChildren(...[grip, head, modes, whole ? null : strip, columns, scroll].filter(Boolean));
        fit();
        settleStrip(strip, slid);
        if (!fresh || again) scroll.scrollTop = keep;
        // The card was clicked: its own options come into view when they are not.
        if (fresh && cardHeading && api.current) {
          const box = scroll.getBoundingClientRect(), top = cardHeading.getBoundingClientRect().top;
          if (top < box.top || top > box.bottom - 120) scroll.scrollTop += top - box.top;
        }
      },
      // Shows the panel while the page shows, and hides it elsewhere. True while it shows.
      sync() {
        const on = !!web && body.getClientRects().length > 0;
        // The page itself is gone, not only left: nothing of it stays behind.
        if (!body.isConnected) {
          if (slide.isOpen()) slide.destroy();
          pill.raise(false);
          panel.hidden = true;
          panel.remove();
          askBox.remove();
          return false;
        }
        if (on === !panel.hidden) return on;
        if (on) {
          attach();
          panel.hidden = false;
          api.refresh(true);
          place();
        } else {
          if (slide.isOpen()) slide.destroy();
          panel.hidden = true;
          pill.raise(false);
          body.style.paddingBottom = '';
        }
        return on;
      },
      // While their Content is open, the buttons under the messages or round the launcher show in the sample.
      showButtons() {
        launcherSlot.classList.toggle('is-corners', api.mode === 'content' && api.current?.part === 'launcher');
        const row = api.mode === 'content' && {'bubble-user': '.bubble-row-user', 'bubble-agent': '.bubble-row-agent'}[api.current?.part];
        for (const gutter of host.querySelectorAll('.turn-gutter[data-designer-shown]')) { gutter.hidden = true; delete gutter.dataset.designerShown; }
        if (row) for (const gutter of host.querySelectorAll(row + ' .turn-gutter')) if (gutter.hidden) { gutter.hidden = false; gutter.dataset.designerShown = ''; }
      },
      changeLevel() {
        api.layout = {...api.layout, cell: '', control: ''};
        api.refresh(true);
        api.settle();
      },
      // Nothing picked: the composer goes and the panel shows the whole chat's options.
      close() {
        clearTimeout(settleTimer);
        api.current = null;
        partPicker.value = '';
        api.mode = 'design';
        drawBoard();
        markGrab();
        askBox.hidden = true;
        unfollow();
        device.style.height = '';
        if (!api.sync()) return;
        api.refresh(true);
        place();
      },
    };
    // The composer draws a moment after the click and grows with its text and chips: it stays clear of the window's foot.
    new ResizeObserver(() => { if (api.current) { placeComposer(); if (sheet()) keepInView(); } }).observe(askBox);
    // The page scrolled: the composer goes with the sample, and the options fill the height left beside it.
    document.addEventListener('scroll', event => {
      if (!body.isConnected || panel.hidden || !event.target.contains?.(canvas)) return;
      if (!sheet()) place();
    }, {capture: true, passive: true});
    // A click away from the chat, its options and the composer closes them; a click on another control keeps them.
    document.addEventListener('click', event => {
      const target = event.target;
      if (!api.current || !body.isConnected || !target.isConnected || [canvas, side, panel, askBox].some(area => area.contains(target))) return;
      if (target.closest('button, a, input, select, textarea, label, summary, dialog, [role="dialog"], [role="menu"], .ctl-list, [role="listbox"], .popover, .save-pill')) return;
      api.close();
    });
    let settleTimer = 0;
    const FOLDED = 48; // the handle and the title
    let folded = phone(); // the sheet closed to its title, as a phone's starts
    const attach = () => { if (!askBox.isConnected) { side.append(panel); document.body.append(askBox); dragOn(panel); } };
    // The card's own options; in the Widget layout also its window's.
    const cardGroups = () => [...(view === 'widget' ? partOptions('window', web.inherited, '', extras()) : []), ...partOptions('frame', web.inherited, '', extras())];
    // The page can be left and come back to by its address, its tabs or the app's menu: the panel follows it.
    // Its width changes too when the conversation beside the page opens or closes.
    let wide = 0;
    new ResizeObserver(() => {
      if (!body.getClientRects().length) { if (!panel.hidden) api.close(); else api.sync(); return; }
      if (panel.hidden) api.settle(); else if (wide !== body.clientWidth) place();
      wide = body.clientWidth;
    }).observe(body);
    let sheetHeight = 0; // the height the person last swiped the sheet to; 0 is the low height
    let dragMoved = false;
    // Closed, the sheet shows its handle and title, with the save pill under them.
    const foldedHeight = () => FOLDED + pill.room();
    const lowHeight = () => Math.max(260, Math.round(window.innerHeight * 0.36));
    // Open to the top, it still leaves the message box in view above it.
    const highHeight = () => Math.max(lowHeight(), window.innerHeight - 24 - (askBox.hidden ? 0 : askBox.offsetHeight + 8));
    function snap(height, {animate = true} = {}) {
      folded = height < lowHeight() * 0.7;
      if (!folded) sheetHeight = height <= lowHeight() + 20 ? 0 : height;
      panel.classList.toggle('is-animating', animate);
      place();
      setTimeout(() => { panel.classList.remove('is-animating'); keepInView(); }, 240);
    }
    // Fits the whole sample into the room above the sheet, so every change shows as it is made.
    function keepInView() {
      if (!api.current) return;
      if (!sheet() || panel.hidden) { reveal(api.where()); return; }
      hover.hidden = true; // the sample moves under it
      const top = pageScroller();
      const room = window.innerHeight - (top === document.scrollingElement ? 0 : Math.max(0, top.getBoundingClientRect().top)) - panel.offsetHeight - (askBox.hidden ? 0 : askBox.offsetHeight + 8);
      // The widget's launcher sits under the sample, so with it picked the sample leaves it room too.
      const under = api.current?.part === 'launcher' && launcherSlot.firstElementChild
        ? Math.max(0, launcherSlot.getBoundingClientRect().bottom - device.getBoundingClientRect().bottom) + 12 : 0;
      device.style.height = Math.max(160, room - 24 - under) + 'px';
      const scroller = pageScroller();
      const ceiling = Math.max(0, scroller === document.scrollingElement ? 0 : scroller.getBoundingClientRect().top);
      const delta = device.getBoundingClientRect().top - ceiling - 12;
      if (Math.abs(delta) > 2) scroller.scrollBy({top: delta, behavior: 'smooth'});
      // Once the sample has eased to its new height, the picked message is scrolled into the room left.
      setTimeout(() => reveal(api.where()), 230);
    }
    // A swipe on the handle or the title moves the sheet; letting go settles it low or tall, and a
    // swipe down from low folds it to its title; a swipe up or a tap on the handle opens it again.
    function dragOn(element) {
      let start = null;
      element.addEventListener('pointerdown', event => {
        if (!sheet() || !event.target.closest('.cd-grip, .cd-pop-head') || event.target.closest('.cd-pop-head button')) return;
        start = {y: event.clientY, height: element.offsetHeight, time: event.timeStamp, lastY: event.clientY, lastTime: event.timeStamp, speed: 0};
        dragMoved = false;
        // On the document: a quick mouse is off the sheet before its first move is seen.
        document.addEventListener('pointermove', move, true);
        document.addEventListener('pointerup', end, true);
        document.addEventListener('pointercancel', end, true);
      });
      const move = event => {
        if (!start) return;
        const moved = event.clientY - start.y;
        if (Math.abs(moved) > 6 && !dragMoved) {
          dragMoved = true;
          // Only now: a captured press would take the handle's own click from it.
          element.setPointerCapture?.(event.pointerId);
        }
        if (!dragMoved) return;
        const span = Math.max(1, event.timeStamp - start.lastTime);
        start.speed = (event.clientY - start.lastY) / span;
        start.lastY = event.clientY;
        start.lastTime = event.timeStamp;
        element.style.height = Math.max(foldedHeight(), Math.min(highHeight(), start.height - moved)) + 'px';
        placeComposer();
      };
      const end = () => {
        document.removeEventListener('pointermove', move, true);
        document.removeEventListener('pointerup', end, true);
        document.removeEventListener('pointercancel', end, true);
        if (!start) return;
        const {speed, height: from} = start;
        const height = element.offsetHeight;
        const low = lowHeight();
        const high = highHeight();
        start = null;
        if (!dragMoved) return;
        setTimeout(() => { dragMoved = false; }, 0);
        if (speed >= -0.4 && height < low * 0.7 || (speed > 0.6 && from <= low + 20)) { snap(0); return; }
        if (speed > 0.4) snap(low);
        else if (speed < -0.4) snap(from < low * 0.7 && height < low + 40 ? low : high);
        else snap(height - low < high - height ? low : high);
      };
    }
    // How far the page's column stands from the window's sides: the sheet stays in it.
    function column() {
      const scroller = pageScroller();
      const page = scroller === document.scrollingElement ? body.closest('.content-body') : scroller;
      if (phone() || !page) return {left: 0, right: 0};
      const box = page.getBoundingClientRect();
      return {left: Math.max(0, Math.round(box.left)), right: Math.max(0, Math.round(window.innerWidth - box.right))};
    }
    function fit() { if (!sheet() && !panel.hidden) place(); }
    function place() {
      panel.classList.toggle('is-sheet', sheet());
      if (sheet()) {
        // The save pill floats over the sheet's foot; the last options scroll clear of it.
        const {left, right} = column();
        pill.raise(true, right);
        panel.style.setProperty('--pill-room', pill.room() + 'px');
        panel.style.setProperty('--sheet-left', left + 'px');
        panel.style.setProperty('--sheet-right', right + 'px');
        const height = Math.min(folded ? foldedHeight() : sheetHeight || lowHeight(), highHeight());
        Object.assign(panel.style, {maxHeight: '', bottom: '0', height: height + 'px'});
        if (!slide.isOpen()) slide.open();
        panel.dataset.snap = folded ? 'folded' : sheetHeight ? 'tall' : 'low';
        // Room under the sample, so the page can scroll any part above the sheet.
        body.style.paddingBottom = height + (askBox.hidden ? 0 : askBox.offsetHeight) + 'px';
        placeComposer();
        return;
      }
      // With room for them the options stand beside the sample.
      device.style.height = '';
      pill.raise(false);
      if (slide.isOpen()) slide.destroy();
      if (panel.parentNode !== side) side.append(panel);
      body.style.paddingBottom = '';
      // From where it stands (or sticks) to the save pill.
      const row = layout.getBoundingClientRect();
      const top = Math.max(row.top, pageScroller().getBoundingClientRect().top + 12);
      // Never past the sample's end, so the page keeps its height whichever part is picked.
      const beside = side.getBoundingClientRect().left >= preview.getBoundingClientRect().right;
      const floor = Math.min(window.innerHeight - 12 - pill.room(), beside ? row.top + preview.offsetHeight : Infinity);
      Object.assign(panel.style, {bottom: '', height: '', maxHeight: Math.max(320, floor - top) + 'px'});
      placeComposer();
    }
    function drawComposer(part, sub, title) {
      // The Designer and the matcher change looks, and the session list has none here.
      askBox.hidden = !askInfo || part === 'sessions';
      if (askBox.hidden) return;
      askBox.setAttribute('aria-label', 'Say what to change: ' + title);
      const typing = ask.composer.focused();
      const chips = ask.panel(part, sub);
      if (ask.composer.element.parentNode === askBox) { destroyCarousels(askBox.firstElementChild); askBox.firstElementChild.replaceWith(chips); } else { destroyCarousels(askBox); askBox.replaceChildren(chips, ask.composer.element); }
      ask.showComposer(title);
      if (typing) ask.composer.focus();
    }
    // The composer opens at the click: just under the clicked part when its edge is near, else just under the pointer,
    // and above instead when there is no room below. It keeps that side as its chips and text grow. On a phone it
    // stands on the options sheet.
    function placeComposer() {
      if (askBox.hidden || !api.current) return;
      if (sheet()) {
        const lift = (parseFloat(panel.style.height) || panel.offsetHeight) + 8;
        const {left, right} = column();
        Object.assign(askBox.style, {left: left + 10 + 'px', right: right + 10 + 'px', width: 'auto', top: 'auto', bottom: lift + 'px'});
        return;
      }
      const NEAR = 120, GAP = 10;
      const width = Math.min(380, window.innerWidth - 24), height = askBox.offsetHeight;
      const floor = window.innerHeight - 12 - pill.room();
      const origin = canvas.getBoundingClientRect();
      if (!api.spot) {
        const a = api.anchor || origin;
        const part = api.current.element?.getBoundingClientRect();
        const under = (part && part.bottom >= a.bottom && part.bottom - a.bottom <= NEAR ? part.bottom : a.bottom) + GAP;
        const over = (part && part.top <= a.top && a.top - part.top <= NEAR ? part.top : a.top) - GAP;
        // Room for its chips too, so it need not move when they arrive.
        const below = under + 130 <= floor || floor - under >= over;
        const x = a.right - a.left > width ? a.left : (a.left + a.right) / 2 - 48;
        // Never over the options beside the sample.
        const edge = side.getBoundingClientRect().left > origin.left + width ? side.getBoundingClientRect().left - 8 : window.innerWidth - 12;
        api.spot = {x: Math.max(12, Math.min(x, edge - width)) - origin.left, under: under - origin.top, over: over - origin.top, below};
      }
      const {x, under, over, below} = api.spot;
      const top = Math.max(12, Math.min(origin.top + (below ? under : over - height), floor - height));
      Object.assign(askBox.style, {left: origin.left + x + 'px', right: 'auto', width: width + 'px', top: top + 'px', bottom: 'auto'});
    }
    // ---- Content mode: the footer's or header's grid in the sample, and its cell or control in the shelf
    function laying() { return !!api.current && api.mode === 'content' && LAYOUT_PARTS.has(api.current.part) && isTop(); }
    // The parts whose controls can be chosen; the messages' need the catalogue of controls.
    function hasContent(part) { return LAYOUT_PARTS.has(part) || (part in CONTENT_AREAS && !!rights); }
    // Content as a list: at the top level the buttons under the messages in their order, at a lower level a switch per control.
    function controlsBody(part) {
      const scroll = node('div', 'cd-pop-body cd-layout-body');
      const area = CONTENT_AREAS[part] || part;
      const all = places(effective, view, 'idle');
      // A lower level's message box list has the Chat options rows too, and each control once whatever stage it shows in.
      const shown = area === 'composer' ? [
        {title: 'Message box', group: 'chat', ids: [...new Set(STAGES.flatMap(([id]) => places(effective, view, id)).filter(place => place.area === 'composer').flatMap(place => place.ids))]},
        ...all.filter(place => place.area === 'options')]
        : area === 'header' ? [{title: 'Header', group: 'chat', ids: all.filter(place => place.area === 'header').flatMap(place => place.ids)}]
          : area === 'launcher' && !isTop() ? [{title: 'Corner buttons', group: 'launcher', ids: all.filter(place => place.area === area).flatMap(place => place.ids)}]
            : all.filter(place => place.area === area);
      const name = (group, id) => catalogue.controls[group]?.[id]?.title || controlName(id);
      if (area === 'launcher' && isTop()) {
        scroll.append(node('h4', 'cd-scope-title', 'Corner buttons'));
        const list = createConfigList(scroll, {label: 'Corner buttons'});
        const at = {view, stage: 'idle'};
        for (const place of shown) {
          const [id = ''] = place.ids;
          // A button sits in one corner, so picking one that stands elsewhere moves it here.
          createSelectRow(list, {title: place.title, value: id,
            options: [['', 'None'], ...Object.keys(catalogue.controls.launcher).map(item => [item, name('launcher', item)])],
            onSave: next => editControls(state => {
              const all = ['launcher', 'corner_buttons', 'enabled'];
              if (next && getAt(effective.components['widget.launcher'][view], all) === false) {
                const layer = layoutLayer(draft, web.inherited, 'widget.launcher', view, all);
                // The corners were off as a whole: only the one chosen here comes on.
                for (const {corner} of shown) setAt(draft, ['widget.launcher', layer, 'launcher', 'corner_buttons', corner, 'enabled'], false);
                setAt(draft, ['widget.launcher', layer, ...all], true);
              }
              move(draft, state, at, next || id, 'launcher', next ? place.key : null);
            })}).row.dataset.place = place.key;
        }
        return scroll;
      }
      for (const {ids, ...rest} of shown) {
        // A lower level lists only what it can be given: the controls that always show are left out.
        const place = {...rest, ids: isTop() ? ids : ids.filter(id => !isFixed(catalogue, rest.group + '.' + id))};
        if (!isTop() && !place.ids.length) continue;
        scroll.append(node('h4', 'cd-scope-title', place.title));
        if (!isTop()) {
          const list = createConfigList(scroll, {label: place.title});
          const above = ladder[ladder.indexOf(level) - 1];
          for (const id of place.ids) {
            const key = place.group + '.' + id;
            const hidden = !levelHas(catalogue, record(), ladder, above, key);
            const row = createToggleRow(list, {title: name(place.group, id), value: hasControl(key), disabled: hidden,
              tip: hidden ? 'Hidden from ' + levelName(above) + ', so it is hidden here too.' : '',
              onSave: on => editControls(state => setLevel(state.record, ladder, level, key, on))});
            row.row.dataset.control = id;
            row.row.classList.toggle('is-lit', api.current?.sub === place.key + '.' + id);
          }
          continue;
        }
        const at = {view, stage: 'idle'};
        const placed = node('ul', 'cd-placed');
        place.ids.forEach((id, index) => {
          const line = node('li', 'cd-placed-row');
          line.dataset.control = id;
          line.classList.toggle('is-lit', api.current?.sub === place.key + '.' + id);
          const shift = (label, text, delta, off) => {
            const item = button(label, () => editControls(state => step(draft, state, at, id, place.group, delta)), 'btn btn-sm cd-shift');
            item.setAttribute('aria-label', 'Move ' + name(place.group, id) + ' ' + text);
            item.disabled = off;
            return item;
          };
          const remove = button('Remove', () => editControls(state => move(draft, state, at, id, place.group, null)));
          remove.setAttribute('aria-label', 'Remove ' + name(place.group, id));
          line.append(node('span', 'cd-placed-name', name(place.group, id)), shift('‹', 'earlier', -1, index === 0),
            shift('›', 'later', 1, index === place.ids.length - 1), remove);
          placed.append(line);
        });
        if (!place.ids.length) placed.append(node('li', 'ac-hint cd-placed-empty', 'Nothing here yet.'));
        scroll.append(placed);
        // Chat options also takes a control over from the header or the message box.
        const free = (place.key === 'options' ? Object.keys(catalogue.controls.chat).filter(id => id !== 'progress' && !ids.includes(id))
          : warehouse(all, catalogue, place.group)).filter(id => accepts(place, id));
        if (!free.length) continue;
        const adds = node('div', 'cd-addlist');
        adds.setAttribute('aria-label', 'Add to ' + place.title.toLowerCase());
        for (const id of free) {
          const chip = button('+ ' + name(place.group, id), () => editControls(state => move(draft, state, at, id, place.group, place.key)), 'cd-template cd-add-control');
          chip.dataset.control = id;
          const from = all.find(item => item.group === place.group && item.ids.includes(id));
          if (from) { chip.classList.add('is-placed'); chip.title = 'Moves here from ' + PLACE_NAMES[from.area]; }
          adds.append(chip);
        }
        scroll.append(node('div', 'cd-subhead', 'Add a button'), adds);
        makeCarousel(adds);
      }
      return scroll;
    }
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
      return {component, stage, tree, cells: layoutCells(component, tree)};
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
          item.title = STAGE_HINTS[id];
          item.setAttribute('role', 'radio');
          item.setAttribute('aria-checked', String(stage === id));
          stages.append(item);
        }
        scroll.append(node('div', 'cd-subhead', 'Stage'), stages);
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
      const at = {view, stage, only: api.layout.only};
      const all = rights ? places(effective, view, stage) : [];
      const here = all.find(place => place.key === component + '/' + cell.key);
      const more = here ? Object.keys(catalogue.controls.chat).filter(id => id !== 'progress' && accepts(here, id)) : [];
      for (const id of new Set([...LAYOUT_IDS[component], ...more])) {
        if (cell.ids.includes(id)) continue;
        if (component === 'composer' && id === 'input' && cell.zone !== 'bar') continue;
        const from = cells.find(item => item.ids.includes(id));
        // A control sits once in the header, the message box or Chat options, so one from another of them leaves it.
        const other = !from && here && accepts(here, id) && all.find(place => place.group === 'chat' && place.area !== component && place.ids.includes(id));
        const chip = button('+ ' + controlName(id), () => (other ? editControls(state => move(draft, state, at, id, 'chat', here.key))
          : editLayout(placeControl(cells, id, cell.key))), 'cd-template cd-add-control');
        chip.dataset.control = id;
        chip.title = from ? 'Moves here from ' + cellName(component, from).toLowerCase() : other ? 'Moves here from ' + PLACE_NAMES[other.area] : 'Adds it here';
        if (from || other) chip.classList.add('is-placed');
        adds.append(chip);
      }
      box.append(node('div', 'cd-subhead', 'Add a control'), adds);
      makeCarousel(adds);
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
    // Escape lets the picked part go; only with nothing picked does it leave the page, as on every settings page.
    for (const area of [body, document]) area.addEventListener('keydown', event => {
      if (event.key !== 'Escape' || !api.current || event.defaultPrevented) return;
      event.preventDefault();
      event.stopPropagation();
      api.close();
    });
    window.addEventListener('resize', () => { if (!panel.hidden) place(); });
    api.place = place;
    return api;
  })();

  // ---- loading: a reload keeps the draft and compares it with the latest saved document
  async function load() {
    status.textContent = '';
    try {
      const first = !web;
      const [next, presets, saved, access, file] = await Promise.all([request(webPath),
        first ? fetch('/config/web/looks.json', {cache: 'no-store'}).then(r => r.json()).catch(() => ({looks: []})) : null,
        first ? import('../../shared/chat-templates/templates.js').then(module => module.loadTemplateOverlays()).catch(() => []) : null,
        request(controlsPath).catch(() => null),
        first ? fetch('/config/web/chat-controls.json', {cache: 'no-store'}).then(r => (r.ok ? r.json() : null)).catch(() => null) : catalogue]);
      catalogue = file;
      // Without them (an older server) the page edits the look only.
      if (catalogue?.controls && access?.effective?.setup) {
        const own = access.overlay || {};
        if (!rights) rightsDraft = structuredClone(own);
        rights = {...access, overlay: own, base: catalogue.agent_setups?.[agentId] || catalogue.default_setup};
        showLevels();
        for (const tick of screenTicks) tick.firstChild.disabled = false;
        if (!sessionsOption.isConnected) partPicker.querySelector('option[value^="bubble-agent"]').before(sessionsOption);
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
  load();
  return {body};
}
