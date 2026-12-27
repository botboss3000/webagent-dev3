'use strict';

// Shared form controls: the switch, dropdown, text field, number stepper and choice
// cards every page uses. One file so they share one look and one behaviour; their
// styles are in controls.css beside this file (loaded by index.html for every page).
//
// A control only draws itself and reports changes through onChange. Saving, rows,
// labels and errors belong to the caller (legacy shared/config-rows/ for setting rows).
// Each returns {element, input, getValue, setValue, setDisabled}: element goes in the
// page, input is the focusable part.

import { requestTouchVibration } from '../vibrate/vibrate.js';
import { wearLook } from '../appearance/panel-look.js';

const ARROW = d => '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="' + d + '"/></svg>';

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

// Counts the opened dropdown lists, for ids of their own.
let lists = 0;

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

/** A dropdown; options are [value, label] pairs. small is the compact size rows use. onChange(value).
 *  It stays a native <select> (callers and tests may set its value or refill its options), but
 *  pressing it opens the app's own list instead of the device picker: the list grows out of the
 *  field's bottom edge (or top, when there is no room below). Typing a letter, open or closed,
 *  highlights the next option starting with what was typed. With onRefused(value) a disabled option
 *  can still be reached and pressed: the value stays and the caller says why it cannot be picked. */
export function createSelect({label = '', options = [], value = '', disabled = false, small = true, onChange, onRefused} = {}) {
  const input = node('select', 'ac-input ctl-select' + (small ? ' ac-input-sm' : ''));
  for (const [optionValue, optionLabel] of options) {
    const option = node('option', '', optionLabel);
    option.value = optionValue;
    input.append(option);
  }
  input.value = value;
  input.disabled = disabled;
  if (label) input.setAttribute('aria-label', label);
  input.setAttribute('aria-haspopup', 'listbox');
  input.setAttribute('aria-expanded', 'false');

  let panel = null;
  let active = -1;
  let typed = '';
  let typedAt = 0;
  const items = () => [...input.options];
  const highlight = index => {
    active = index;
    if (!panel) return;
    [...panel.children].forEach((row, i) => row.classList.toggle('is-active', i === index));
    const row = panel.children[index];
    row?.scrollIntoView({block: 'nearest'});
    // The focus stays on the field, so a screen reader is told which row the arrows reached.
    if (row) input.setAttribute('aria-activedescendant', row.id);
  };
  const choose = index => {
    const option = items()[index];
    if (option?.disabled) { if (onRefused) { close(true); onRefused(option.value); } return; }
    close(true);
    if (!option || option.value === input.value) return;
    input.value = option.value;
    input.dispatchEvent(new Event('change', {bubbles: true}));
  };
  // Type-ahead: different letters typed within 0.7 s add up to a prefix ("cla" finds Claude);
  // one letter pressed again, however fast, moves to the next option starting with it.
  const typeAhead = key => {
    const now = Date.now();
    typed = now - typedAt < 700 ? typed + key.toLowerCase() : key.toLowerCase();
    typedAt = now;
    const repeat = [...typed].every(letter => letter === typed[0]);
    const prefix = repeat ? typed[0] : typed;
    const list = items();
    const from = panel ? active : input.selectedIndex;
    const start = repeat ? from + 1 : Math.max(from, 0);
    for (let step = 0; step < list.length; step += 1) {
      const index = (start + step) % list.length;
      if ((onRefused || !list[index].disabled) && list[index].textContent.trim().toLowerCase().startsWith(prefix)) {
        if (panel) highlight(index); else choose(index);
        return;
      }
    }
  };
  // The list joins the field on the side it opens: the field's corners on that side go square
  // and the list's far corners take the field's own radius, so any rounding, a pill's included,
  // lines up with the list (a square field stays square). Set inline while open, because page
  // styles may round the field more specifically, and put back on every close.
  const JOIN = {below: ['border-bottom-left-radius', 'border-bottom-right-radius'],
    above: ['border-top-left-radius', 'border-top-right-radius']};
  let joined = null;
  const cornerRadius = (value, height) => {
    const size = parseFloat(value) || 0;
    return Math.min(String(value).trim().endsWith('%') ? size / 100 * height : size, height / 2);
  };
  const join = side => {
    const style = getComputedStyle(input);
    const height = input.getBoundingClientRect().height;
    const corner = side === 'below' ? ['borderTopLeftRadius', 'borderTopRightRadius']
      : ['borderBottomLeftRadius', 'borderBottomRightRadius'];
    panel.style.setProperty('--ctl-select-radius-l', cornerRadius(style[corner[0]], height) + 'px');
    panel.style.setProperty('--ctl-select-radius-r', cornerRadius(style[corner[1]], height) + 'px');
    joined = JOIN[side].map(prop => [prop, input.style.getPropertyValue(prop), input.style.getPropertyPriority(prop)]);
    JOIN[side].forEach(prop => input.style.setProperty(prop, '0px', 'important'));
  };
  const unjoin = () => {
    joined?.forEach(([prop, value, priority]) => {
      if (value) input.style.setProperty(prop, value, priority); else input.style.removeProperty(prop);
    });
    joined = null;
  };
  const place = () => {
    const rect = input.getBoundingClientRect();
    const below = window.innerHeight - rect.bottom - 8;
    const up = below < Math.min(panel.scrollHeight, 200) && rect.top > below;
    unjoin();
    join(up ? 'above' : 'below');
    panel.dataset.placement = input.dataset.open = up ? 'above' : 'below';
    panel.style.left = rect.left + 'px';
    panel.style.width = rect.width + 'px';
    panel.style.maxHeight = Math.max(120, (up ? rect.top : below) - 8) + 'px';
    panel.style.top = up ? '' : rect.bottom - 1 + 'px';
    panel.style.bottom = up ? window.innerHeight - rect.top - 1 + 'px' : '';
  };
  const outside = event => { if (event.target !== input && !panel?.contains(event.target)) close(); };
  const reflow = event => { if (!panel?.contains(event.target)) close(); };
  function open() {
    if (panel || input.disabled) return;
    panel = node('div', 'ctl-select-panel' + (small ? ' ctl-select-panel-sm' : ''));
    panel.setAttribute('role', 'listbox');
    panel.setAttribute('aria-label', input.getAttribute('aria-label') || '');
    panel.id = 'ctl-select-' + (lists += 1);
    input.setAttribute('aria-controls', panel.id);
    items().forEach((option, index) => {
      const row = node('div', 'ctl-select-option', option.textContent);
      row.setAttribute('role', 'option');
      row.setAttribute('aria-selected', String(option.selected));
      row.id = panel.id + '-' + index;
      if (option.disabled) row.setAttribute('aria-disabled', 'true');
      if (option.disabled && onRefused) row.classList.add('is-explained');
      row.addEventListener('pointerdown', event => event.preventDefault());
      row.addEventListener('click', event => { requestTouchVibration(event); choose(index); });
      row.addEventListener('pointermove', () => highlight(index));
      panel.append(row);
    });
    wearLook(panel, input, 'small');
    document.body.append(panel);
    place();
    highlight(input.selectedIndex);
    input.setAttribute('aria-expanded', 'true');
    document.addEventListener('pointerdown', outside, true);
    window.addEventListener('scroll', reflow, true);
    window.addEventListener('resize', close);
  }
  function close(keepFocus = false) {
    if (!panel) return;
    panel.remove();
    panel = null;
    unjoin();
    delete input.dataset.open;
    input.setAttribute('aria-expanded', 'false');
    input.removeAttribute('aria-controls');
    input.removeAttribute('aria-activedescendant');
    document.removeEventListener('pointerdown', outside, true);
    window.removeEventListener('scroll', reflow, true);
    window.removeEventListener('resize', close);
    if (keepFocus) input.focus();
  }
  // Stop the device picker: pressing the field opens (or closes) the app's list instead.
  const press = event => {
    if (event.button > 0 || input.disabled) return;
    event.preventDefault();
    input.focus();
    requestTouchVibration(event);
    if (panel) close(); else open();
  };
  input.addEventListener('mousedown', press);
  input.addEventListener('touchstart', press, {passive: false});
  input.addEventListener('blur', () => setTimeout(() => { if (document.activeElement !== input) close(); }));
  input.addEventListener('keydown', event => {
    const count = items().length;
    // Only the list closes, not also the subpage or drawer the field is in.
    if (event.key === 'Escape' && panel) { close(true); event.preventDefault(); event.stopPropagation(); }
    else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      if (!panel) { open(); return; }
      highlight((active + (event.key === 'ArrowDown' ? 1 : count - 1)) % count);
    } else if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); if (panel) choose(active); else open(); }
    else if (event.key === 'Tab') close();
    else if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
      event.preventDefault();
      typeAhead(event.key);
    }
  });
  input.addEventListener('change', () => onChange?.(input.value));
  return {element: input, input, getValue: () => input.value,
    setValue: next => { input.value = next; }, setDisabled: off => { input.disabled = !!off; if (off) close(); }};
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

/** A number field drawn as a stepper: arrows inside the field, clamped to min/max. unit (or a
 *  currency symbol) is drawn inside the field after the number, prefix before it.
 *  onChange(number) after an arrow press or when a typed value is settled; onInput(number) while typing. */
export function createStepper({label = '', value = 0, min, max, step = 1, unit = '', prefix = '', disabled = false, onInput, onChange} = {}) {
  const element = node('span', 'ac-num-stepper');
  const input = node('input', 'ac-input ac-config-num');
  input.type = 'number';
  input.inputMode = 'numeric';
  input.value = String(value);
  if (min != null) input.min = String(min);
  if (max != null) input.max = String(max);
  input.step = String(step);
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
  const paint = () => {
    down.disabled = disabled || (min != null && Number(input.value) <= min);
    up.disabled = disabled || (max != null && Number(input.value) >= max);
  };
  const settle = () => {
    const number = clamp(Number(input.value));
    if (!Number.isFinite(number) || !input.checkValidity()) { input.setAttribute('aria-invalid', 'true'); return; }
    input.removeAttribute('aria-invalid');
    input.value = String(number);
    paint();
    onChange?.(number);
  };
  const nudge = (event, direction) => {
    requestTouchVibration(event);
    input.value = String(clamp((Number(input.value) || 0) + direction * step));
    settle();
  };
  input.addEventListener('input', () => { if (input.value !== '') onInput?.(Number(input.value)); });
  input.addEventListener('change', settle);
  down.addEventListener('click', event => nudge(event, -1));
  up.addEventListener('click', event => nudge(event, 1));
  paint();
  return {element, input, getValue: () => Number(input.value),
    setValue: next => { input.value = String(next); paint(); },
    setRange: (low, high) => { min = low; max = high; input.min = String(low); input.max = String(high); paint(); },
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
