'use strict';

// Shared form controls: the switch, dropdown, text field, number stepper and choice
// cards every page uses. One file so they share one look and one behaviour; their
// styles are in controls.css beside this file (loaded by index.html for every page).
//
// A control only draws itself and reports changes through onChange. Saving, rows,
// labels and errors belong to the caller (legacy shared/config-rows/ for setting rows).
// Each returns {element, input, getValue, setValue, setDisabled}: element goes in the
// page, input is the focusable part.

import { joinList } from '../select-list/select-list.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';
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
