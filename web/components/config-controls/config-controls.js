'use strict';

// Shared form controls: the switch, dropdown, text field, number stepper, slider, segments, chips,
// ticks and choice cards every page uses. One file so they share one look and one behaviour; their
// styles are in controls.css beside this file (loaded by index.html for every page).
//
// A control only draws itself and reports changes through onChange. Saving, rows,
// labels and errors belong to the caller (legacy shared/config-rows/ for setting rows).
// Each returns {element, input, getValue, setValue, setDisabled}: element goes in the
// page, input is the focusable part.

import { joinList } from '../select-list/select-list.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';
import { createRollingNumber } from '../rolling-number/rolling-number.js';
import { groupTyped, numberText, textNumber } from './number-text.js';

const ARROW = d => '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="' + d + '"/></svg>';

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

/** The on/off switch. onChange(checked). */
export function createSwitch({label = '', value = false, disabled = false, onChange} = {}) {
  const element = node('label', 'conn-toggle-wrap');
  const input = node('input', 'conn-toggle');
  input.type = 'checkbox';
  input.checked = !!value;
  input.disabled = disabled;
  if (label) input.setAttribute('aria-label', label);
  const track = node('span', 'conn-toggle-track');
  track.setAttribute('aria-hidden', 'true');
  element.append(input, track);
  input.addEventListener('click', event => requestTouchVibration(event));
  input.addEventListener('change', () => onChange?.(input.checked));
  return {element, input, getValue: () => input.checked,
    setValue: next => { input.checked = !!next; }, setDisabled: off => { input.disabled = !!off; }};
}

/** A dropdown; options are [value, label] pairs, or {group, options} for a titled group of them.
 *  small is the compact size rows use. onChange(value).
 *  It is a native <select> (callers and tests may set its value or refill its options) that opens
 *  the app's own list, as every select does: see web/components/select-list. With onRefused(value) a
 *  disabled option can still be reached and pressed: the value stays and the caller says why. action
 *  puts a button at the end of each row of the list (see joinList in select-list.js). */
export function createSelect({label = '', options = [], value = '', disabled = false, small = true, onChange, onRefused, action} = {}) {
  const input = node('select', 'ac-input ctl-select' + (small ? ' ac-input-sm' : ''));
  const fill = (parent, list) => {
    for (const entry of list) {
      if (entry.group) {
        const group = node('optgroup');
        group.label = entry.group;
        fill(group, entry.options);
        parent.append(group);
        continue;
      }
      const option = node('option', '', entry[1]);
      option.value = entry[0];
      parent.append(option);
    }
  };
  fill(input, options);
  input.value = value;
  input.disabled = disabled;
  if (label) input.setAttribute('aria-label', label);
  const list = joinList(input, {onRefused, action});
  input.addEventListener('change', () => onChange?.(input.value));
  return {element: input, input, getValue: () => input.value,
    setValue: next => { input.value = next; }, setDisabled: off => { input.disabled = !!off; if (off) list.close(); }};
}

/** A one-line text field. onInput(value) on every keystroke, onChange(value) when it is left. */
export function createTextField({label = '', value = '', placeholder = '', maxLength, type = 'text', disabled = false,
  onInput, onChange} = {}) {
  const input = node('input', 'ac-input');
  input.type = type;
  input.value = value;
  input.placeholder = placeholder;
  if (maxLength) input.maxLength = maxLength;
  input.disabled = disabled;
  if (label) input.setAttribute('aria-label', label);
  input.addEventListener('input', () => onInput?.(input.value));
  input.addEventListener('blur', () => onChange?.(input.value));
  return {element: input, input, getValue: () => input.value,
    setValue: next => { input.value = next; }, setDisabled: off => { input.disabled = !!off; }};
}

let counted = 0; // names each count in words, which its field points to

/** A field of several lines, plain text. It is `minHeight` tall, grows with its text to `maxHeight` and then scrolls.
 *  `defaultText` is what applies while it is empty: it stands there in grey, whole. How many characters it holds, of
 *  `maxLength` when it has a limit, rolls along at its bottom right. `bytes`: the server counts that limit in bytes, where a
 *  letter with an accent or an emoji takes more than one; so does the count. onInput(value) on every keystroke. */
export function createTextArea({label = '', value = '', placeholder = '', defaultText = '', maxLength, bytes = false, minHeight = 60, maxHeight = 340,
  disabled = false, onInput} = {}) {
  const element = node('div', 'ctl-area'), text = node('div', 'ctl-area-text'), input = node('textarea', 'ac-input');
  const standIn = node('div', 'ctl-area-default'), count = node('div', 'ctl-area-count'), said = node('span');
  const size = () => (bytes ? new TextEncoder().encode(input.value).length : input.value.length);
  const number = createRollingNumber({value: bytes ? new TextEncoder().encode(value).length : value.length}), limit = maxLength ? maxLength.toLocaleString('en-US') : '';
  element.style.setProperty('--area-min', minHeight + 'px');
  element.style.setProperty('--area-max', maxHeight + 'px');
  input.value = value;
  input.placeholder = placeholder;
  input.disabled = disabled;
  if (maxLength) input.maxLength = maxLength;
  if (label) input.setAttribute('aria-label', label);
  standIn.setAttribute('aria-hidden', 'true');
  count.append(number.element, ...(limit ? [node('span', '', '/ ' + limit)] : []));
  count.setAttribute('aria-hidden', 'true');
  // A screen reader hears the count on entering the field, not at each keystroke.
  said.hidden = true;
  said.id = 'ctl-area-said-' + (counted += 1);
  input.setAttribute('aria-describedby', said.id);
  text.append(input, standIn);
  element.append(text, count, said);
  // The box around the text is the field too: a press beside the text goes to it.
  element.addEventListener('mousedown', event => { if (event.target === input) return; event.preventDefault(); if (!grip.contains(event.target)) input.focus(); });
  // The browser's own resize corner belongs to the text, so it would stand above the count's line. This one is the box's: a drag
  // sets the height of the text, between its least and its most, and from then on it keeps that height.
  const grip = node('div', 'ctl-area-grip');
  grip.innerHTML = '<svg viewBox="0 0 12 12" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M1.5 10.5l9-9M6.5 10.5l4-4"/></svg>';
  grip.setAttribute('aria-hidden', 'true');
  element.append(grip);
  let drag = null;
  grip.addEventListener('pointerdown', event => {
    if (event.button > 0 || drag) return;
    event.preventDefault();
    grip.setPointerCapture(event.pointerId);
    drag = {id: event.pointerId, y: event.clientY, from: text.getBoundingClientRect().height};
  });
  grip.addEventListener('pointermove', event => {
    if (event.pointerId !== drag?.id) return;
    const height = Math.round(Math.min(maxHeight, Math.max(minHeight, drag.from + event.clientY - drag.y)));
    if (!element.classList.contains('is-sized') && height === Math.round(drag.from)) return;
    element.classList.add('is-sized');
    input.style.height = '';
    text.style.height = height + 'px';
  });
  for (const end of ['pointerup', 'pointercancel', 'lostpointercapture']) grip.addEventListener(end, event => { if (event.pointerId === drag?.id) drag = null; });
  grip.addEventListener('click', event => event.preventDefault()); // in a label, it would put the cursor in the text
  // A pull on the corner is not a pull on the page (refresh.js, rubber-band.js).
  grip.addEventListener('touchstart', event => event.stopPropagation(), {passive: true});
  // Where the browser can't size a field to its text, it grows here.
  const grow = () => {
    if (element.classList.contains('is-sized') || globalThis.CSS?.supports?.('field-sizing', 'content')) return;
    input.style.height = 'auto';
    if (input.scrollHeight) input.style.height = input.scrollHeight + 2 + 'px';
  };
  const paint = () => {
    const shown = !input.value && !!standIn.textContent;
    element.classList.toggle('is-default', shown);
    standIn.hidden = !shown;
    number.setValue(size());
    count.classList.toggle('is-over', !!maxLength && number.getValue() > maxLength);
    grow();
    said.textContent = number.getValue().toLocaleString('en-US') + (limit ? ' of ' + limit : '') + ' characters';
  };
  const setDefaultText = next => {
    standIn.textContent = next || '';
    input.placeholder = next ? '' : placeholder;
    if (next) input.setAttribute('aria-placeholder', next); else input.removeAttribute('aria-placeholder');
    paint();
  };
  input.addEventListener('input', () => { paint(); onInput?.(input.value); });
  setDefaultText(defaultText);
  requestAnimationFrame(grow); // it has no height before it is on the page
  return {element, input, getValue: () => input.value, setValue: next => { input.value = next ?? ''; paint(); }, setDefaultText,
    setDisabled: off => { input.disabled = !!off; }};
}

/** A state field: a dropdown's box naming a state in its colour. `show(words, tone)`, with tone 'off' (grey),
 *  'request' (orange) or 'loaded' (green). Pressing it is the caller's: it opens the menu that changes the state.
 *  A `fixed` one can't be changed and is no button. */
export function createStateField({disabled = false, fixed = false} = {}) {
  const element = node(fixed ? 'span' : 'button', 'ac-input ac-input-sm ctl-state');
  // The words have a span of their own: the save spinner and the draft's tint are drawn in the field too.
  const words = node('span');
  element.append(words);
  if (!fixed) {
    element.type = 'button';
    element.disabled = disabled;
    element.setAttribute('aria-haspopup', 'menu');
    element.insertAdjacentHTML('beforeend', ARROW('m6 9 6 6 6-6'));
  }
  return {element, input: element, show: (text, tone = 'off') => { words.textContent = text; element.dataset.tone = tone; }};
}

/** A number field drawn as a stepper: arrows inside the field, clamped to min/max. unit (or a
 *  currency symbol) is drawn inside the field after the number, prefix before it.
 *  onChange(number) after an arrow press or when a typed value is settled; onInput(number) while typing. */
export function createStepper({label = '', value = 0, min, max, step = 1, unit = '', prefix = '', disabled = false, onInput, onChange} = {}) {
  const element = node('span', 'ac-num-stepper');
  const input = node('input', 'ac-input ac-config-num');
  // A browser's own number field can't show commas, so this is a text field that does its work.
  input.type = 'text';
  input.inputMode = Number.isInteger(step) ? 'numeric' : 'decimal';
  input.autocomplete = 'off';
  input.setAttribute('role', 'spinbutton');
  input.value = numberText(value);
  input.disabled = disabled;
  if (label) input.setAttribute('aria-label', label);
  const down = node('button', 'ac-num-step ac-num-down');
  const up = node('button', 'ac-num-step ac-num-up');
  down.type = up.type = 'button';
  down.innerHTML = ARROW('m15 18-6-6 6-6');
  up.innerHTML = ARROW('m9 18 6-6-6-6');
  down.setAttribute('aria-label', 'Decrease' + (label ? ' ' + label : ''));
  up.setAttribute('aria-label', 'Increase' + (label ? ' ' + label : ''));
  element.append(down, input, up);
  // The affixes sit in the field beside the number; the input pads by their width in characters.
  for (const [text, side] of [[prefix, 'prefix'], [unit, 'unit']]) {
    if (!text) continue;
    element.classList.add('has-' + side);
    element.style.setProperty('--ctl-' + side + '-ch', String([...text].length));
    input.before(node('span', 'ac-num-affix ac-num-' + side, text));
  }
  const clamp = number => Math.min(max ?? Infinity, Math.max(min ?? -Infinity, number));
  const fractions = !Number.isInteger(step);
  const now = () => textNumber(input.value, fractions);
  const say = (name, number) => { if (number == null || !Number.isFinite(number)) input.removeAttribute(name); else input.setAttribute(name, String(number)); };
  const paint = () => {
    say('aria-valuenow', input.value === '' ? null : now());
    say('aria-valuemin', min);
    say('aria-valuemax', max);
    down.disabled = disabled || (min != null && now() <= min);
    up.disabled = disabled || (max != null && now() >= max);
  };
  // In range and on a step, counted from the lowest value.
  const fits = number => {
    const steps = (number - (min ?? 0)) / step;
    return clamp(number) === number && Math.abs(steps - Math.round(steps)) < 1e-6;
  };
  let typing = false;
  const settle = () => {
    typing = false;
    const number = input.value.trim() === '' ? clamp(0) : now();
    if (!Number.isFinite(number) || !fits(number)) { input.setAttribute('aria-invalid', 'true'); return; }
    input.removeAttribute('aria-invalid');
    input.value = numberText(number);
    paint();
    onChange?.(number);
  };
  const nudge = (event, direction) => {
    requestTouchVibration(event);
    input.value = numberText(clamp((now() || 0) + direction * step));
    settle();
  };
  input.addEventListener('beforeinput', event => {
    if (event.inputType === 'insertText' && /[^\d.,\s-]/.test(event.data || '')) event.preventDefault();
  });
  input.addEventListener('input', event => {
    typing = true;
    // Where fractions are taken a typed comma may be a decimal one, so the commas wait until the field is left.
    if (!event.isComposing && !fractions) {
      const typed = groupTyped(input.value, input.selectionStart ?? input.value.length);
      if (typed.text !== input.value) { input.value = typed.text; input.setSelectionRange(typed.caret, typed.caret); }
    }
    if (Number.isFinite(now()) && input.value !== '') onInput?.(now());
  });
  input.addEventListener('change', settle);
  // Writing the commas can keep the browser from seeing a change, so the field says it itself.
  const done = () => { if (typing) input.dispatchEvent(new Event('change', {bubbles: true})); };
  input.addEventListener('blur', done);
  input.addEventListener('keydown', event => {
    if (event.key === 'Enter') done();
    if (input.readOnly || !['ArrowUp', 'ArrowDown'].includes(event.key)) return;
    event.preventDefault();
    nudge(event, event.key === 'ArrowUp' ? 1 : -1);
  });
  down.addEventListener('click', event => nudge(event, -1));
  up.addEventListener('click', event => nudge(event, 1));
  paint();
  return {element, input, getValue: () => (Number.isFinite(now()) ? now() : 0),
    setValue: next => { input.value = numberText(next); paint(); },
    setRange: (low, high) => { min = low; max = high; paint(); },
    setDisabled: off => { disabled = !!off; input.disabled = disabled; paint(); }};
}

/** Radio cards, one per option {value, title, hint, extra}; extra is an element shown in the card. onChange(value). */
export function createChoiceCards({label = '', options = [], value = '', disabled = false, onChange} = {}) {
  const element = node('div', 'ctl-choices');
  element.setAttribute('role', 'radiogroup');
  if (label) element.setAttribute('aria-label', label);
  const name = 'ctl-' + Math.random().toString(36).slice(2);
  let current = value;
  const inputs = options.map(option => {
    const card = node('label', 'ctl-choice');
    const input = node('input');
    input.type = 'radio';
    input.name = name;
    input.value = option.value;
    input.checked = option.value === value;
    input.disabled = disabled;
    const text = node('span', 'ctl-choice-text');
    text.append(node('span', 'ctl-choice-title', option.title));
    if (option.hint) text.append(node('span', 'ctl-choice-hint', option.hint));
    card.append(input, text);
    if (option.extra) card.append(option.extra);
    element.append(card);
    input.addEventListener('click', event => requestTouchVibration(event));
    input.addEventListener('change', () => {
      if (!input.checked) return;
      current = input.value;
      onChange?.(current);
    });
    return input;
  });
  const setValue = next => { for (const input of inputs) input.checked = input.value === next; current = next; };
  return {element, input: inputs[0] || null, getValue: () => current, setValue,
    setDisabled: off => { for (const input of inputs) input.disabled = !!off; }};
}

/** A slider with its number in a small field beside it; `unit` is drawn in the field. A value that is not a
 *  number shows as "not set" (a faint slider, an empty field). onInput(number) at each step while it slides;
 *  onChange(number) when it is let go or the field is left, with undefined for an emptied field. */
export function createSlider({label = '', value, min = 0, max = 100, step = 1, unit = '', disabled = false, onInput, onChange} = {}) {
  const element = node('span', 'ctl-slider'), range = node('input', 'ctl-range'), box = node('span', 'ctl-slider-value');
  const input = node('input', 'ac-input ac-input-sm');
  Object.assign(range, {type: 'range', min, max, step, disabled});
  Object.assign(input, {type: 'number', min, max, step, placeholder: '–', disabled});
  if (label) { range.setAttribute('aria-label', label); input.setAttribute('aria-label', label + ' value'); }
  box.append(input);
  if (unit) {
    box.append(node('span', 'ctl-slider-unit', unit));
    box.style.setProperty('--ctl-unit-ch', String([...unit].length));
  }
  element.append(range, box);
  const is = next => typeof next === 'number' && Number.isFinite(next);
  let current;
  const paint = () => {
    element.classList.toggle('is-unset', !is(current));
    range.style.setProperty('--ctl-filled', (is(current) && max > min ? Math.min(1, Math.max(0, (current - min) / (max - min))) : 0) * 100 + '%');
  };
  const setValue = next => {
    current = is(next) ? next : undefined;
    range.value = current ?? min;
    input.value = current ?? '';
    paint();
  };
  range.addEventListener('input', () => { current = Number(range.value); input.value = range.value; paint(); onInput?.(current); });
  range.addEventListener('change', () => { setValue(Number(range.value)); onChange?.(current); });
  input.addEventListener('change', () => {
    setValue(input.value === '' ? undefined : Math.min(max, Math.max(min, Number(input.value))));
    onChange?.(current);
  });
  setValue(value);
  return {element, input, range, getValue: () => current, setValue,
    setDisabled: off => { range.disabled = input.disabled = !!off; }};
}

/** A chip: one of a row of words to press. With `picked` true or false it is one choice of several (put the row in
 *  a role="radiogroup"); without, it does something, such as adding what it names. */
export function createChip({label = '', hint = '', picked, disabled = false, onPress} = {}) {
  const element = node('button', 'ctl-chip', label);
  element.type = 'button';
  element.disabled = disabled;
  if (hint) element.title = hint;
  const setPicked = next => { element.setAttribute('role', 'radio'); element.setAttribute('aria-checked', String(!!next)); };
  if (picked !== undefined) setPicked(picked);
  element.addEventListener('click', event => { requestTouchVibration(event); onPress?.(event); });
  return {element, input: element, setPicked, setDisabled: off => { element.disabled = !!off; }};
}

/** A few small boxes to tick, in columns of one width so that rows of them line up under a heading (createTickHead).
 *  options are {value, label, hint, checked, disabled}; onChange(value, checked). `inputs` maps each value to its box. */
export function createTicks({label = '', options = [], onChange} = {}) {
  const element = node('span', 'ctl-ticks'), inputs = new Map();
  element.setAttribute('role', 'group');
  if (label) element.setAttribute('aria-label', label);
  for (const option of options) {
    const box = node('label', 'ctl-tick'), input = node('input');
    Object.assign(input, {type: 'checkbox', checked: !!option.checked, disabled: !!option.disabled});
    input.setAttribute('aria-label', option.label);
    if (option.hint) box.title = option.hint;
    input.addEventListener('click', event => requestTouchVibration(event));
    input.addEventListener('change', () => onChange?.(option.value, input.checked));
    box.append(input);
    inputs.set(option.value, input);
    element.append(box);
  }
  return {element, inputs};
}

/** The heading over columns of ticks: options are {label, short}. */
export function createTickHead(options = []) {
  const element = node('span', 'ctl-ticks ctl-ticks-head');
  for (const {label, short} of options) element.append(Object.assign(node('span', '', short), {title: label}));
  return element;
}
