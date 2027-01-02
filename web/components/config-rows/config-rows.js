'use strict';

// Shared configuration rows: one look and one save behaviour for every setting on a
// config page. A row is the app's option-row frame (.list / .list-row, styled in
// components/list/list.css) around one control from web/components/config-controls/config-controls.js, in the
// .list-control slot. What the rows add is styled in config-rows.css.
//
// Saving. A row either saves as you go (pass onSave: it gets the new value and returns a
// promise; the spinner, check and revert-on-failure come from dom-utils.js) or belongs to
// a form (pass form from createConfigForm and a key: the form collects the draft and
// saves it with one Save button). With draft, an onSave writes a page draft: the spinner
// shows, but no check, since nothing is live until the page's Save.

import { _markSaving, _flashSaveCheck } from '../models/dom-utils.js';
import { tipBadge } from '../tooltip/tooltip.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';
import { createRichTextEditor } from '../rich-text-editor/rich-text-editor.js';
import { icon } from '../icon/icon.js';
import { ADDRESSES } from './web-address.js';
import { createSwitch, createSelect, createTextArea, createTextField, createStepper, createChoiceCards } from '../config-controls/config-controls.js';

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

/** The bordered list a group of rows lives in (its dividers inset from the edges, config-rows.css);
 *  plain places the rows directly on the caller's stage. */
export function createConfigList(host, {label = '', plain = false, beside = false} = {}) {
  const list = node('div', (plain ? 'cfr-stage' : 'list cfr-list') + (beside ? ' cfr-beside' : ''));
  if (label) list.setAttribute('aria-label', label);
  host.append(list);
  return list;
}

/* Row shell: title (with optional help badge) and its hint under it on the left, the control
   on the right. Stacked rows put the field under the title. */
function shell(list, {title, hint, tip, stacked = false, hover = true}) {
  const row = node('div', 'list-row cfr-row' + (stacked ? ' cfr-stacked' : '') + (hover ? '' : ' cfr-no-hover'));
  const label = node('div', 'list-text cfr-label');
  const name = node('div', 'list-title', title);
  const badge = tipBadge(tip);
  if (badge) name.append(' ', badge);
  label.append(name);
  if (hint) label.append(node('div', 'list-hint', hint));
  const control = node('div', stacked ? 'cfr-field' : 'list-control');
  const error = node('p', 'cfr-error');
  // Announced when it changes, without making every row a status region of the page.
  error.setAttribute('aria-live', 'polite');
  row.append(label, control, error);
  list?.append(row);
  return {row, control, error};
}

/** A brief row, for a list of things that open, such as an agent's skills and tools: its hint stays on one line
 *  until the row has the class `list-row-open`. `field` is the control at its right; opening the row, and what
 *  shows under it then, is the caller's. */
export function createBriefRow(list, {title, hint, field = null, className = ''} = {}) {
  const {row, control} = shell(list, {title, hint, hover: true});
  row.querySelector('.cfr-error').remove();
  row.classList.add('cfr-brief', ...className.split(' ').filter(Boolean));
  if (field) control.append(field);
  return {row, control, name: row.querySelector('.list-title'), hint: row.querySelector('.list-hint')};
}

/** A group of rows that opens in place: its title, `count` after it and an arrow. `lead` is an element before the title,
 *  such as a picture. `fill(stage)` draws the rows when it first opens. Returns the <details> and its stage. */
export function createConfigGroup(host, {title, count, lead = null, open = false, fill} = {}) {
  const group = node('details', 'cfr-group'), head = node('summary', 'cfr-group-head'), stage = node('div', 'cfr-stage');
  if (lead) head.append(lead);
  head.append(node('span', 'cfr-group-title', title));
  if (count !== undefined) head.append(node('span', 'cfr-group-count', String(count)));
  head.insertAdjacentHTML('beforeend', icon('chevron', 16));
  group.append(head, stage);
  let drawn = false;
  const draw = () => { if (group.open && !drawn) { drawn = true; fill?.(stage); } };
  group.open = open;
  draw();
  group.addEventListener('toggle', draw);
  host?.append(group);
  return {group, head, stage};
}

/** A small heading between the rows of one list. */
export function createRowHeading(list, title) {
  const heading = node('div', 'cfr-heading', title);
  list?.append(heading);
  return heading;
}

/** A setting that can have a value of its own for some of several layouts (or levels, or themes): its title, then a line
 *  for each value. `changed` marks the title; `note` stands at its right where nothing can be ticked.
 *  addValue({label, ticks, controls, wide, app, onReset}) adds one: `label` says whose value it is, where there are
 *  several; `ticks` (createTicks) choose where it counts; `controls` are its fields, `wide` ones the whole width.
 *  A value of this agent's own gets a button back to the app's (`onReset`); another shows "App" (`app`, its hover text). */
export function createValuesRow(list, {title, changed = false, note = ''} = {}) {
  const row = node('div', 'list-row cfr-row cfr-no-hover cfr-values');
  const head = node('div', 'cfr-values-head'), name = node('div', 'list-title', title);
  if (changed) name.append(Object.assign(node('span', 'cfr-changed'), {title: 'Changed for this agent'}));
  head.append(name);
  if (note) head.append(node('span', 'cfr-note', note));
  row.append(head);
  list?.append(row);
  return {row, addValue({label = '', ticks = null, controls = [], wide = false, app = '', onReset = null}) {
    const value = node('div', 'cfr-value' + (wide ? ' is-wide' : ''));
    if (label) {
      const line = node('div', 'cfr-values-head');
      line.append(node('span', 'cfr-value-label', label));
      if (ticks) line.append(ticks);
      value.append(line);
    } else if (ticks) head.append(ticks);
    const line = node('div', 'cfr-value-line'), fields = node('div', 'cfr-fields');
    if (onReset) {
      const reset = node('button', 'btn btn-icon btn-quiet cfr-reset');
      reset.type = 'button';
      reset.innerHTML = icon('undo', 15);
      reset.title = 'Use the app’s value';
      reset.setAttribute('aria-label', 'Use the app’s value for ' + title);
      reset.addEventListener('click', event => { requestTouchVibration(event); onReset(); });
      line.append(reset);
    } else if (app) line.append(Object.assign(node('span', 'cfr-app', 'App'), {title: app}));
    fields.append(...controls);
    line.append(fields);
    value.append(line);
    row.append(value);
    return value;
  }};
}

/** A thing in an order, such as a button in a bar: its name, arrows to move it (`earlier` and `later` are {label,
 *  onPress, disabled}; a list that can't be reordered leaves them out) and its actions ({label, words, onPress,
 *  disabled, hint}; `label` is the button's, `words` what it is called aloud). `buttons` are the actions' own. */
export function createOrderRow(list, {title, earlier = null, later = null, actions = []} = {}) {
  const row = node('div', 'list-row cfr-row cfr-no-hover cfr-order'), bar = node('div', 'cfr-order-actions');
  const make = ({label, words = label, onPress, disabled = false, hint = ''}, className, glyph = '') => {
    const button = node('button', 'btn btn-quiet ' + className, glyph ? '' : label);
    button.type = 'button';
    if (glyph) button.innerHTML = icon(glyph, 16);
    button.disabled = disabled;
    button.setAttribute('aria-label', words);
    if (hint) button.title = hint;
    button.addEventListener('click', event => { requestTouchVibration(event); onPress(event); });
    bar.append(button);
    return button;
  };
  row.append(node('div', 'list-title', title), bar);
  if (earlier) make(earlier, 'btn-icon', 'chevron-left');
  if (later) make(later, 'btn-icon', 'chevron');
  const buttons = actions.map(action => make(action, 'btn-sm'));
  list?.append(row);
  return {row, buttons};
}

/* One save path for every row. Returns commit(value, previous, revert). */
function saver({key, form, onSave, control, error, draft}) {
  if (form && key) form.register(key);
  return async (value, previous, revert) => {
    error.textContent = '';
    if (form && key) { form.set(key, value); return; }
    if (!onSave) return;
    _markSaving(control);
    try {
      await onSave(value);
      _flashSaveCheck(control, draft ? 'draft' : true);
    } catch (failure) {
      const message = failure?.message || 'Not saved';
      _flashSaveCheck(control, false, message);
      error.textContent = message;
      revert(previous);
    }
  };
}

/** An on/off switch row. */
export function createToggleRow(list, {title, hint, tip, hover = true, value = false, disabled = false, key, form, onSave, draft} = {}) {
  const {row, control, error} = shell(list, {title, hint, tip, hover});
  const commit = saver({key, form, onSave, control, error, draft});
  const toggle = createSwitch({label: title, value, disabled,
    onChange: checked => commit(checked, !checked, prior => toggle.setValue(prior))});
  // A row's switch stays in its row: a subpage only lifts an unmarked switch into its header.
  toggle.element.dataset.inlineSwitch = '';
  control.append(toggle.element);
  if (form && key) form.set(key, toggle.getValue(), true);
  return {row, control: toggle.input, getValue: toggle.getValue, setValue: toggle.setValue, setDisabled: toggle.setDisabled};
}

/** A dropdown row; options are [value, label] pairs (or {group, options}). With colourPair, the
 *  'custom' option shows a light and a dark colour input beside the dropdown and the value is then
 *  that {light, dark} pair of hex colours (the web chat's `colour` settings). action puts a button
 *  on each row of the open list (createSelect). */
export function createSelectRow(list, {title, hint, tip, hover = true, options = [], value = '', colourPair = false, disabled = false,
  action, key, form, onSave, draft} = {}) {
  const {row, control, error} = shell(list, {title, hint, tip, hover});
  const commit = saver({key, form, onSave, control, error, draft});
  const isPair = next => colourPair && next != null && typeof next === 'object';
  let current = value;
  const save = next => {
    if (JSON.stringify(next) === JSON.stringify(current) && !form) return;
    const previous = current;
    current = next;
    commit(next, previous, setValue);
  };
  const select = createSelect({label: title, options, value: isPair(value) ? 'custom' : value, disabled, action, onChange: next => {
    if (!pair) return save(next);
    pair.hidden = next !== 'custom';
    // "custom" saves once a colour is picked.
    if (next !== 'custom') save(next);
  }});
  let pair = null, light = null, dark = null;
  control.append(select.element);
  if (colourPair) {
    [light, dark] = ['light', 'dark'].map(shade => {
      const input = node('input', 'ac-input cfr-colour-input');
      input.type = 'color';
      input.setAttribute('aria-label', title + ' ' + shade + ' colour');
      input.value = (isPair(value) && value[shade]) || '#000000';
      input.disabled = disabled;
      input.addEventListener('change', () => save({light: light.value, dark: dark.value}));
      return input;
    });
    pair = node('span', 'cfr-length');
    pair.hidden = !isPair(value);
    pair.append(light, dark);
    control.append(pair);
  }
  const setValue = next => {
    select.setValue(isPair(next) ? 'custom' : next);
    if (isPair(next)) { light.value = next.light; dark.value = next.dark; }
    if (pair) pair.hidden = !isPair(next);
    current = isPair(next) ? next : select.getValue();
  };
  if (!isPair(value)) current = select.getValue();
  if (form && key) form.set(key, current, true);
  return {row, control: select.input, getValue: () => current, setValue,
    setDisabled: off => { select.setDisabled(off); if (pair) { light.disabled = off; dark.disabled = off; } }};
}

/** A row around a control the caller makes, for a setting no other row draws. `slot` takes the control. */
export function createControlRow(list, {title, hint, tip, hover = true} = {}) {
  const {row, control} = shell(list, {title, hint, tip, hover});
  return {row, slot: control};
}

/** A one-line text row; saves when the field is left, or 700 ms after typing stops. short draws
 *  the field at the narrow width a number takes, for a short value. */
export function createTextRow(list, {title, hint, tip, value = '', placeholder = '', maxLength, disabled = false,
  stacked = false, short = false, hover = true, key, form, onSave, draft} = {}) {
  const {row, control, error} = shell(list, {title, hint, tip, stacked, hover});
  const commit = saver({key, form, onSave, control, error, draft});
  let saved = value;
  let timer = null;
  const flush = () => {
    clearTimeout(timer);
    timer = null;
    if (field.getValue() === saved && !form) return;
    const previous = saved;
    saved = field.getValue();
    commit(saved, previous, prior => { field.setValue(prior); saved = prior; });
  };
  const field = createTextField({label: title, value, placeholder, maxLength, disabled,
    onInput: next => {
      if (form && key) { form.set(key, next); return; }
      clearTimeout(timer);
      timer = setTimeout(flush, 700);
    },
    onChange: () => { if (!form) flush(); }});
  field.element.classList.toggle('cfr-short', short);
  control.append(field.element);
  if (form && key) form.set(key, value, true);
  return {row, control: field.input, getValue: field.getValue,
    setValue: next => { field.setValue(next); saved = next; }, setDisabled: field.setDisabled};
}

/** A number row drawn as the shared stepper (arrows inside the field, clamped to min/max);
 *  unit (or a currency's prefix), when given, is drawn inside the field. With units (for
 *  example ['px', '%']) a unit dropdown sits beside the stepper and the value is {width, unit};
 *  ranges ({px: {min, max, start}, …}) gives each unit its own limits, and choosing a unit then
 *  starts from its `start`. */
export function createNumberRow(list, {title, hint, tip, hover = true, value = 0, min, max, step = 1, unit = '', prefix = '', units = null, ranges = null,
  disabled = false, key, form, onSave, draft} = {}) {
  const {row, control, error} = shell(list, {title, hint, tip, hover});
  const commit = saver({key, form, onSave, control, error, draft});
  const read = next => units ? {width: Number(next?.width ?? 0), unit: units.includes(next?.unit) ? next.unit : units[0]}
    : Number(next);
  let saved = read(value);
  const limit = () => { const range = ranges?.[select?.getValue()]; if (range) stepper.setRange(range.min, range.max); return range; };
  const show = next => { select?.setValue(next.unit); limit(); stepper.setValue(units ? next.width : next); saved = next; };
  const changed = () => {
    if (select && select.getValue() !== saved.unit) { const range = limit(); if (range) stepper.setValue(range.start); }
    const next = units ? {width: stepper.getValue(), unit: select.getValue()} : stepper.getValue();
    if (JSON.stringify(next) === JSON.stringify(saved) && !form) return;
    const previous = saved;
    saved = next;
    commit(next, previous, show);
  };
  const stepper = createStepper({label: title, value: units ? saved.width : value, min, max, step, unit, prefix, disabled,
    // In a form, typing marks the draft changed at once so Save is ready before the field is left.
    onInput: number => { if (form && key) form.set(key, units ? {...saved, width: number} : number); },
    onChange: changed});
  const select = units ? createSelect({label: title + ' unit', options: units.map(choice => [choice, choice]),
    value: saved.unit, disabled, onChange: changed}) : null;
  limit();
  if (select) {
    const pair = node('span', 'cfr-length');
    pair.append(stepper.element, select.element);
    control.append(pair);
  } else control.append(stepper.element);
  if (form && key) form.set(key, saved, true);
  return {row, control: stepper.input, getValue: () => units ? {...saved} : stepper.getValue(),
    setValue: next => show(read(next)),
    setDisabled: off => { stepper.setDisabled(off); select?.setDisabled(off); }};
}

/** A choice row: radio cards under the title; options are {value, title, hint}. */
export function createChoiceRow(list, {title, hint, tip, hover = true, options = [], value = '', disabled = false, key, form, onSave, draft} = {}) {
  const {row, control, error} = shell(list, {title, hint, tip, stacked: true, hover});
  const commit = saver({key, form, onSave, control, error, draft});
  let current = value;
  const cards = createChoiceCards({label: title, options, value, disabled, onChange: next => {
    const previous = current;
    current = next;
    commit(next, previous, prior => { cards.setValue(prior); current = prior; });
  }});
  control.append(cards.element);
  if (form && key) form.set(key, current, true);
  return {row, control: cards.element, getValue: cards.getValue,
    setValue: next => { cards.setValue(next); current = next; }, setDisabled: cards.setDisabled};
}

/** A long text row: a plain field of several lines under the title. Saves 900 ms after typing stops. `defaultText` is
 *  what applies while it is empty, shown in grey; setDefaultText(text) changes it. */
export function createLongTextRow(list, {title, hint, tip, hover = true, value = '', placeholder, defaultText = '', maxLength, bytes,
  minHeight = 120, maxHeight = 340, disabled = false, key, form, onSave, draft} = {}) {
  const {row, control, error} = shell(list, {title, hint, tip, stacked: true, hover});
  let saved = value;
  let timer = null;
  const commit = saver({key, form, onSave, control, error, draft});
  const area = createTextArea({value, label: title, placeholder, defaultText, maxLength, bytes, minHeight, maxHeight, disabled,
    onInput: text => {
      if (form && key) { form.set(key, text); return; }
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (text === saved) return;
        const previous = saved;
        saved = text;
        commit(text, previous, prior => { area.setValue(prior); saved = prior; });
      }, 900);
    }});
  if (form && key) form.set(key, value, true);
  control.append(area.element);
  return {row, control: area.input, getValue: area.getValue, setDefaultText: area.setDefaultText,
    setValue: next => { area.setValue(next); saved = next; }, setDisabled: area.setDisabled};
}

/* A row of fields for a list of short texts: one for each, with a button that takes it away, and one empty field for
   the next, which appears as soon as the last one is filled, until there are `max`. `split(value)` and `join(texts)`
   turn the saved value into texts and back. `as` is how one text is handled: show(text) as it is shown,
   complete(typed) as it should read once its field is left, save(shown) as it is saved ('' for one that can't be),
   problem(typed) what to say then. */
function fieldsRow(list, {title, hint, tip, hover, value, placeholder, disabled, each, remove, inputMode = 'text', maxLength, max = Infinity,
  split, join, as, unique = false, pasted = split, onInvalid, key, form, onSave, draft}) {
  const {row, control, error} = shell(list, {title, hint, tip, stacked: true, hover});
  const commit = saver({key, form, onSave, control, error, draft});
  const once = texts => (unique ? [...new Set(texts)] : texts);
  const alike = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const group = node('div', 'cfr-fieldlist');
  group.setAttribute('role', 'group');
  group.setAttribute('aria-label', title);
  let saved = value, given = value, off = disabled, timer = null;
  const fields = () => [...group.querySelectorAll('.cfr-fieldlist-item > input')];
  // A text nobody touched is saved as it was, whatever it is shown as.
  const read = input => (input.value === input.dataset.shown ? input.dataset.saved : (shown => shown && as.save(shown))(as.complete(input.value)));
  const wrong = input => Boolean(input.value.trim()) && !read(input);
  const getValue = () => {
    const all = once(fields().map(read).filter(Boolean));
    // The same texts are the same value, however the saved one was written.
    return [saved, given].find(one => alike(once(split(one)), all)) ?? join(all);
  };
  const check = () => {
    const bad = fields().filter(wrong), before = group.hasAttribute('aria-invalid');
    for (const input of fields()) if (bad.includes(input)) input.setAttribute('aria-invalid', 'true'); else input.removeAttribute('aria-invalid');
    if (bad.length) group.setAttribute('aria-invalid', 'true'); else group.removeAttribute('aria-invalid');
    error.textContent = bad.length ? as.problem(bad[0].value.trim()) : '';
    if (before !== bad.length > 0) onInvalid?.();
  };
  const send = () => {
    clearTimeout(timer);
    const next = getValue();
    if (alike(next, saved) && !form) return;
    const previous = saved;
    saved = next;
    void commit(next, previous, setValue).then(() => { if (fields().some(wrong)) check(); });
  };
  const leave = input => {
    const shown = as.complete(input.value);
    if (shown && input.value !== input.dataset.shown) input.value = shown;
    send();
    check();
  };
  function add(text = '', after = null) {
    const item = node('div', 'cfr-fieldlist-item'), input = node('input', 'ac-input'), away = node('button', 'btn btn-icon btn-quiet');
    Object.assign(input, {type: 'text', inputMode, autocomplete: 'off', placeholder, disabled: off, value: text && as.show(text)});
    if (inputMode === 'url') Object.assign(input, {autocapitalize: 'off', spellcheck: false});
    if (maxLength) input.maxLength = maxLength;
    Object.assign(input.dataset, {saved: text, shown: input.value});
    input.setAttribute('aria-label', each);
    input.addEventListener('input', () => { room(input); clearTimeout(timer); timer = setTimeout(send, 700); });
    input.addEventListener('blur', () => leave(input));
    input.addEventListener('keydown', event => { if (event.key === 'Enter') { event.preventDefault(); next(); } });
    // Several pasted at once each get a field, as far as there is room.
    input.addEventListener('paste', event => {
      const [first, ...rest] = pasted(event.clipboardData?.getData('text') || '').map(one => (maxLength ? one.slice(0, maxLength) : one));
      if (!rest.length || input.value.trim()) return;
      event.preventDefault();
      input.value = first;
      let last = item;
      for (const one of rest) {
        if (fields().filter(field => field.value.trim()).length >= max) break;
        const spare = fields().length >= max ? fields().find(field => !field.value.trim()) : null;
        last = spare ? spare.parentElement : add('', last);
        last.firstChild.value = one;
        leave(last.firstChild);
      }
      room(input);
      leave(input);
    });
    away.type = 'button';
    away.innerHTML = icon('close', 15);
    away.title = 'Remove';
    away.setAttribute('aria-label', remove);
    away.disabled = off;
    away.addEventListener('click', event => {
      requestTouchVibration(event);
      const near = item.nextElementSibling || item.previousElementSibling;
      item.remove();
      room();
      (near || group.lastChild).firstChild.focus();
      send();
      check();
    });
    item.append(input, away);
    if (after) after.after(item); else group.append(item);
    return item;
  }
  const empty = () => fields().filter(input => !input.value.trim());
  // Always one empty field, while there is room: a new one under the last when all are filled, and no second one when `here` is emptied.
  function room(here = null) {
    const free = empty();
    if (!free.length) { if (fields().length < max) add(); }
    else for (const input of free) if (free.includes(here) ? input !== here : input !== free.at(-1)) input.parentElement.remove();
  }
  const next = () => empty()[0]?.focus();
  function setValue(now) {
    saved = given = now;
    group.replaceChildren();
    for (const one of split(saved)) add(one);
    room();
    check();
  }
  control.append(group);
  setValue(value);
  if (form && key) form.set(key, value, true);
  return {row, control: group, getValue, setValue,
    setDisabled: to => { off = !!to; for (const part of control.querySelectorAll('input, button')) part.disabled = off; }};
}

/** A row for a list of short texts, such as starter questions: a field for each with a button that takes it away, and
 *  an empty one for the next, which appears once the last is filled, until there are `max`. The value is an array of
 *  texts, trimmed, without the empty ones. `each` names one of them aloud ("Starter question"). */
export function createListRow(list, {title, hint, tip, hover = false, value = [], placeholder = 'Add another', each = title, max, maxLength,
  disabled = false, key, form, onSave, draft} = {}) {
  const tidy = text => String(text ?? '').replace(/\s+/g, ' ').trim();
  return fieldsRow(list, {title, hint, tip, hover, value, placeholder, disabled, each, remove: 'Remove this one', max, maxLength,
    split: texts => (texts || []).map(tidy).filter(Boolean), join: texts => texts, pasted: text => text.split(/\n/).map(tidy).filter(Boolean),
    as: {show: text => text, complete: tidy, save: text => text, problem: () => ''}, key, form, onSave, draft});
}

/** A row of web addresses, in fields as createListRow's. A typed address is completed when its field is left
 *  (web-address.js): "google.com" becomes "https://www.google.com". `kind` is 'website', 'page' or 'site' (ADDRESSES).
 *  The value is one text, as saved: an address per line, without the fields that hold none; those say so and keep
 *  their text. `control` is aria-invalid while there is such a field; onInvalid() runs when that changes. */
export function createAddressRow(list, {title, hint, tip, hover = false, value = '', kind = 'website', placeholder = 'Enter url', disabled = false,
  onInvalid, key, form, onSave, draft} = {}) {
  const {between, show, complete, save} = ADDRESSES[kind];
  return fieldsRow(list, {title, hint, tip, hover, value: value ?? '', placeholder, disabled, each: title + ' address', remove: 'Remove this address', inputMode: 'url', unique: true,
    split: text => String(text ?? '').split(between).filter(Boolean), join: all => all.join('\n'),
    as: {show, complete, save, problem: typed => `“${typed}” is not a web address, so it isn’t saved.`}, onInvalid, key, form, onSave, draft});
}

/** A read-only text row (skills, prompt slots): the shared editor without its toolbar. */
export function createReadTextRow(list, {title, hint, tip, hover = true, value = '', placeholder = 'Loading…', minHeight = 60, maxHeight = 340} = {}) {
  const {row, control} = shell(list, {title, hint, tip, stacked: true, hover});
  control.classList.add('cfr-read');
  const editor = createRichTextEditor({value, label: title, placeholder, readOnly: true, minHeight, maxHeight});
  control.append(editor.element);
  return {row, control: editor.element, setValue: editor.setValue};
}

/** A row of buttons; actions are {label, kind: 'primary'|'danger'|'', onClick}. */
export function createActionRow(list, {title, hint, tip, hover = true, actions = []} = {}) {
  const {row, control, error} = shell(list, {title, hint, tip, hover});
  const bar = node('div', 'cfr-actions');
  const buttons = actions.map(action => {
    const button = node('button', 'btn' + (action.kind ? ' btn-' + action.kind : ''), action.label);
    button.type = 'button';
    button.addEventListener('click', async event => {
      requestTouchVibration(event);
      error.textContent = '';
      button.disabled = true;
      try { await action.onClick?.(event); }
      catch (failure) { error.textContent = failure?.message || 'Action failed'; }
      finally { button.disabled = false; }
    });
    bar.append(button);
    return button;
  });
  control.append(bar);
  return {row, control: bar, buttons};
}

/** A form: rows that save together with one Save button, plus Reset and an optional unsaved-changes note.
 *  onSave(values) and onReset() return promises; values maps each row key to its draft.
 *  showDirty=false hides only the neutral note; Saving, Saved and errors still show.
 *  showSaved=false hides Saving and Saved, for a form that does not save (sign-in); errors still show. */
export function createConfigForm(host, {onSave, onReset, saveLabel = 'Save', resetLabel = '', showDirty = true, showSaved = true} = {}) {
  const values = new Map();
  const savedValues = new Map();
  const bar = node('div', 'cfr-form-bar');
  const state = node('span', 'cfr-form-state');
  state.setAttribute('role', 'status');
  const reset = resetLabel ? node('button', 'btn', resetLabel) : null;
  const save = node('button', 'btn btn-primary', saveLabel);
  if (reset) reset.type = 'button';
  save.type = 'button';
  save.disabled = true;
  bar.append(state, ...(reset ? [reset] : []), save);
  const dirty = () => [...values].some(([key, value]) => JSON.stringify(savedValues.get(key)) !== JSON.stringify(value));
  const paint = (text, kind = '') => {
    const isDirty = dirty();
    if (text === undefined) {
      text = showDirty && isDirty ? 'Unsaved changes' : '';
      kind = showDirty && isDirty ? 'dirty' : '';
    }
    state.textContent = text;
    state.dataset.state = kind;
    save.disabled = !isDirty;
  };
  const form = {
    element: bar,
    register: key => { if (!values.has(key)) values.set(key, undefined); },
    set: (key, value, initial = false) => {
      values.set(key, value);
      if (initial) savedValues.set(key, value);
      paint();
    },
    values: () => Object.fromEntries(values),
    attach: () => host.append(bar),
  };
  save.addEventListener('click', async event => {
    requestTouchVibration(event);
    paint(showSaved ? 'Saving…' : '');
    // After paint, which enables the button for unsaved values: one press sends once.
    save.disabled = true;
    try {
      await onSave?.(form.values());
      for (const [key, value] of values) savedValues.set(key, value);
      paint(showSaved ? 'Saved' : '');
    } catch (failure) {
      paint(failure?.message || 'Not saved', 'error');
      save.disabled = false;
    }
  });
  reset?.addEventListener('click', async event => {
    requestTouchVibration(event);
    try { await onReset?.(); paint(); }
    catch (failure) { paint(failure?.message || 'Not reset', 'error'); }
  });
  return form;
}
