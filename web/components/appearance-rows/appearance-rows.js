'use strict';

// One row of the appearance editor: a title with a state badge, the value the app (or the
// agent's Common layer) gives it, the control that edits it, and the two escape hatches, "None"
// (paint nothing) and "Use app value" (inherit again). Drawn in the shared settings register
// look (.ac-list / .ac-ability-row, the same rows config-rows.js draws); its own styles are in
// appearance-rows.css, loaded here so the row works wherever it is placed.
//
// A row saves as you go: the control calls onAction(leaf, {set|none|unset}); the promise's
// failure is shown under the row (a 400's reason) and the row goes back to what it held.

import { _markSaving, _flashSaveCheck } from '../models/dom-utils.js';
import { createSelect, createStepper, createSwitch, createTextField } from '../config-controls/config-controls.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';
import { TONES, boxText, colourOf, describeValue, makePair, parseBox, pickerHex } from './appearance-model.js';

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};
let styled = false;
function ensureStyles() {
  if (styled || typeof document === 'undefined') return;
  styled = true;
  const link = node('link');
  link.rel = 'stylesheet';
  link.href = new URL('./appearance-rows.css', import.meta.url).href;
  document.head.append(link);
}
const BADGES = {inherited: 'Inherited', own: 'This agent', none: 'None (this agent)'};
const DEFAULT_PAIR = ['#ffffff', '#1c1c1c'];

const actionButton = (label, onClick) => {
  const button = node('button', 'ac-btn ac-btn-sm', label);
  button.type = 'button';
  button.style.webkitTapHighlightColor = 'transparent';
  button.addEventListener('click', event => { requestTouchVibration(event); onClick(); });
  return button;
};
const optionsOf = (words, current) => {
  const list = words.map(word => [word, word]);
  if (current && !words.includes(current)) list.push([current, current]);
  return list;
};
function fillSelect(select, options, value) {
  select.replaceChildren(...options.map(([optionValue, label]) => {
    const option = node('option', '', label);
    option.value = optionValue;
    return option;
  }));
  select.value = value;
}

/** Draw one leaf into `list`. ctx: {disabled, styles (names for a style choice), unsetLabel, appLabel}.
 *  Returns {row, refresh(leaf, ctx)}; refresh repaints state and value after any save. */
export function createAppearanceRow(list, firstLeaf, firstCtx, onAction) {
  ensureStyles();
  let leaf = firstLeaf;
  let ctx = firstCtx;
  const row = node('div', 'ac-ability-row cfr-row cfr-stacked apr-row');
  row.dataset.leaf = leaf.id;
  const label = node('div', 'ac-ability-label cfr-label');
  const name = node('div', 'ac-ability-name', leaf.title);
  const badge = node('span', 'apr-badge');
  name.append(' ', badge);
  const inheritedLine = node('div', 'ac-ability-desc apr-app');
  label.append(name, inheritedLine);
  const field = node('div', 'cfr-field apr-field');
  const editor = node('div', 'apr-editor');
  const buttons = node('div', 'apr-buttons');
  const noneButton = actionButton('None', () => run({none: true}));
  noneButton.title = 'Paint nothing for this key';
  const unsetButton = actionButton('Use app value', () => run({unset: true}));
  buttons.append(noneButton, unsetButton);
  field.append(editor, buttons);
  const error = node('p', 'cfr-error');
  error.setAttribute('aria-live', 'polite');
  row.append(label, field, error);
  list.append(row);

  const run = async action => {
    error.textContent = '';
    _markSaving(field);
    try {
      await onAction(leaf, action);
      _flashSaveCheck(field, true);
    } catch (failure) {
      const message = failure?.message || 'Not saved';
      _flashSaveCheck(field, false, message);
      error.textContent = message;
      paint();
    }
  };
  const shown = () => (leaf.state === 'own' ? leaf.own : leaf.state === 'none' ? undefined : (leaf.effective ?? leaf.inherited));

  // ---- editors, one per control kind; each returns {paint(), disable(off)}
  const spec = leaf.spec;
  const parts = [];
  const unit = text => { if (text) editor.append(node('span', 'cfr-unit', text)); };
  if (spec.kind === 'whole') {
    editor.append(node('span', 'apr-whole', 'This whole part paints nothing for this agent.'));
  } else if (spec.kind === 'colour') {
    const words = spec.words || [];
    const mode = createSelect({label: leaf.title + ' colour type', options: [['tone', 'Tone'], ['pair', 'Light / dark pair']], value: 'tone'});
    const tone = createSelect({label: leaf.title + ' tone', options: [['', 'Choose…'], ...[...words, ...TONES].map(t => [t, t])], value: ''});
    const pickers = node('span', 'apr-pair');
    const picker = (title, fallback) => {
      const input = node('input', 'apr-picker');
      input.type = 'color';
      input.value = fallback;
      input.setAttribute('aria-label', leaf.title + ' ' + title);
      const wrap = node('label', 'apr-picker-wrap', title + ' ');
      wrap.append(input);
      return {input, wrap};
    };
    const light = picker('Light', DEFAULT_PAIR[0]);
    const dark = picker('Dark', DEFAULT_PAIR[1]);
    pickers.append(light.wrap, dark.wrap);
    const showMode = value => { tone.element.hidden = value !== 'tone'; pickers.hidden = value !== 'pair'; mode.setValue(value); };
    mode.input.addEventListener('change', () => {
      showMode(mode.getValue());
      if (mode.getValue() === 'pair') seedPair(colourOf(shown()));
    });
    tone.input.addEventListener('change', () => { if (tone.getValue()) run({set: tone.getValue()}); });
    const commitPair = () => run({set: makePair(light.input.value, dark.input.value)});
    light.input.addEventListener('change', commitPair);
    dark.input.addEventListener('change', commitPair);
    const seedPair = colour => {
      light.input.value = pickerHex(colour.light) || DEFAULT_PAIR[0];
      dark.input.value = pickerHex(colour.dark) || DEFAULT_PAIR[1];
    };
    editor.append(mode.element, tone.element, pickers);
    parts.push({
      paint() {
        const colour = colourOf(shown());
        if (colour.mode === 'pair') { showMode('pair'); seedPair(colour); }
        else { showMode('tone'); tone.setValue(colour.mode === 'tone' ? colour.tone : ''); }
      },
      disable(off) { mode.setDisabled(off); tone.setDisabled(off); light.input.disabled = dark.input.disabled = off; },
    });
  } else if (spec.kind === 'number') {
    const words = spec.words || [];
    let word = null;
    let kindSelect = null;
    const stepper = createStepper({label: leaf.title, value: '', min: spec.min, max: spec.max, step: spec.step,
      onChange: number => run({set: number})});
    if (words.length) {
      kindSelect = createSelect({label: leaf.title + ' kind', options: [['number', 'Number'], ...words.map(w => [w, w])], value: 'number'});
      kindSelect.input.addEventListener('change', () => {
        const next = kindSelect.getValue();
        stepper.element.hidden = next !== 'number';
        if (next !== 'number') run({set: next});
      });
      editor.append(kindSelect.element);
    }
    editor.append(stepper.element);
    unit(spec.unit);
    parts.push({
      paint() {
        const value = shown();
        word = typeof value === 'string' ? value : null;
        stepper.setValue(typeof value === 'number' ? value : '');
        if (kindSelect) { kindSelect.setValue(word || 'number'); stepper.element.hidden = !!word; }
      },
      disable(off) { stepper.setDisabled(off); kindSelect?.setDisabled(off); },
    });
  } else if (spec.kind === 'select' || spec.kind === 'style') {
    const select = createSelect({label: leaf.title, options: [['', 'Choose…']], value: ''});
    select.input.addEventListener('change', () => { if (select.getValue()) run({set: select.getValue()}); });
    editor.append(select.element);
    parts.push({
      paint() {
        const value = shown();
        const base = spec.kind === 'style' ? (ctx.styles || []).map(s => [s, s]) : spec.options;
        const current = typeof value === 'string' ? value : '';
        const options = [['', 'Choose…'], ...base];
        if (current && !options.some(([v]) => v === current)) options.push([current, current]);
        fillSelect(select.input, options, current);
      },
      disable(off) { select.setDisabled(off); },
    });
  } else if (spec.kind === 'toggle') {
    const toggle = createSwitch({label: leaf.title, value: false, onChange: checked => run({set: checked})});
    toggle.element.dataset.inlineSwitch = '';
    editor.append(toggle.element);
    parts.push({paint() { toggle.setValue(shown() === true); }, disable(off) { toggle.setDisabled(off); }});
  } else if (spec.kind === 'text' || spec.kind === 'box') {
    const box = spec.kind === 'box';
    const text = createTextField({label: leaf.title, value: '', maxLength: 200,
      placeholder: box ? 'top right bottom left' : '', onChange: value => {
        if (value === (box ? boxText(shown()) : String(shown() ?? ''))) return;
        if (!box) { run({set: value}); return; }
        try { run({set: parseBox(value, spec)}); }
        catch (failure) { error.textContent = failure.message; }
      }});
    editor.append(text.element);
    parts.push({
      paint() { const value = shown(); text.setValue(box ? boxText(value) : value == null ? '' : String(value)); },
      disable(off) { text.setDisabled(off); },
    });
  } else {
    const code = node('code', 'apr-readonly');
    editor.append(code);
    parts.push({paint() { code.textContent = describeValue(leaf.state === 'own' ? leaf.own : leaf.inherited); }, disable() {}});
  }

  function paint() {
    row.dataset.state = leaf.state;
    badge.textContent = BADGES[leaf.state];
    badge.dataset.state = leaf.state;
    let line = leaf.inherited === undefined ? (ctx.appLabel || 'App value: not set') : 'App value: ' + describeValue(leaf.inherited);
    // A Common override reaches this layer too: say so, so the inherited row is not misread.
    if (leaf.state === 'inherited' && leaf.effective !== undefined
      && JSON.stringify(leaf.effective) !== JSON.stringify(leaf.inherited) && leaf.inherited !== undefined) {
      line += ' · now ' + describeValue(leaf.effective) + ' (from Common)';
    }
    inheritedLine.textContent = line;
    for (const part of parts) part.paint();
    const off = !!ctx.disabled;
    for (const part of parts) part.disable(off);
    noneButton.hidden = !(leaf.noneAllowed && leaf.state !== 'none') || spec.kind === 'whole';
    noneButton.disabled = off;
    unsetButton.hidden = leaf.state === 'inherited';
    unsetButton.textContent = ctx.unsetLabel || 'Use app value';
    unsetButton.disabled = off;
  }
  paint();
  return {row, leaf: () => leaf, refresh(next, nextCtx = ctx) { leaf = next; ctx = nextCtx; paint(); }};
}
