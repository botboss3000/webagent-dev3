'use strict';

// The app's own colour picker: a shade square (saturation across, brightness down), a hue slider
// and a hex field with a sample. It replaces the browser's colour dialog, which looks different on
// every device and cannot be styled.
//
//   createColourPicker({value, label, onInput})   // {element, setValue}: the picker to place yourself
//   openColourPicker({anchor, value, label, onInput, onClose})   // the picker in a popover by anchor
//   createColourField({value, label, onInput, onChange})   // {element, …}: a field that shows a colour and opens it
//
// onInput(hex) runs on every change with an upper-case #RRGGBB. The styles load by themselves.

import { loadStyle } from '../popover/load-style.js';
import { openPopover } from '../popover/popover.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';

const CSS = new URL('./colour-picker.css', import.meta.url).href;
const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
const within = value => Math.max(0, Math.min(1, value));
const percent = value => Math.round(value * 100) + '%';

/** '#abc', 'abc', '#AABBCC' or 'aabbcc' as '#AABBCC'; '' when it is not a hex colour. */
export function readHex(text) {
  const found = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(String(text || '').trim());
  if (!found) return '';
  const digits = found[1].length === 3 ? [...found[1]].map(digit => digit + digit).join('') : found[1];
  return '#' + digits.toUpperCase();
}

/** Hue (0–360), saturation and value (0–1) of a '#RRGGBB'. A grey or black keeps the hue (and
 *  for black the saturation) it was given in `was`, so the slider does not jump. */
export function hexToHsv(hex, was = {h: 0, s: 0}) {
  const [r, g, b] = [1, 3, 5].map(at => parseInt(hex.slice(at, at + 2), 16) / 255);
  const v = Math.max(r, g, b);
  const span = v - Math.min(r, g, b);
  if (!v) return {h: was.h, s: was.s, v: 0};
  if (!span) return {h: was.h, s: 0, v};
  const sector = v === r ? (g - b) / span : v === g ? (b - r) / span + 2 : (r - g) / span + 4;
  return {h: (sector * 60 + 360) % 360, s: span / v, v};
}

/** '#RRGGBB' of a hue, saturation and value. */
export function hsvToHex({h, s, v}) {
  const part = n => {
    const k = (n + h / 60) % 6;
    return Math.round((v - v * s * Math.max(0, Math.min(k, 4 - k, 1))) * 255).toString(16).padStart(2, '0');
  };
  return ('#' + part(5) + part(3) + part(1)).toUpperCase();
}

export function createColourPicker({value = '#000000', label = 'Colour', onInput = () => {}} = {}) {
  loadStyle(CSS);
  let hex = readHex(value) || '#000000';
  let now = hexToHsv(hex);
  const element = node('div', 'colour-picker');
  element.setAttribute('role', 'group');
  element.setAttribute('aria-label', label);
  const shades = node('div', 'colour-shades');
  const thumb = node('span', 'colour-thumb');
  thumb.tabIndex = 0;
  thumb.setAttribute('role', 'slider');
  thumb.setAttribute('aria-label', 'Shade');
  shades.append(thumb);
  const hue = Object.assign(node('input', 'colour-hue'), {type: 'range', min: 0, max: 359, step: 1});
  hue.setAttribute('aria-label', 'Hue');
  const code = Object.assign(node('input', 'ac-input'), {type: 'text', maxLength: 7, spellcheck: false, autocomplete: 'off', autocapitalize: 'characters'});
  const line = node('label', 'colour-code');
  const sample = node('span', 'colour-sample');
  sample.setAttribute('aria-hidden', 'true');
  line.append(sample, node('span', 'colour-code-label', 'Hex'), code);
  element.append(shades, hue, line);

  // While the hex is being typed it is left as typed; only its validity shows.
  function show({typing = false} = {}) {
    element.style.setProperty('--colour', hex);
    element.style.setProperty('--colour-hue', `hsl(${Math.round(now.h)} 100% 50%)`);
    thumb.style.left = percent(now.s);
    thumb.style.top = percent(1 - now.v);
    thumb.setAttribute('aria-valuenow', String(Math.round(now.s * 100)));
    thumb.setAttribute('aria-valuetext', `Saturation ${percent(now.s)}, brightness ${percent(now.v)}`);
    hue.value = String(Math.min(359, Math.round(now.h)));
    if (!typing) code.value = hex;
    code.setAttribute('aria-invalid', String(!readHex(code.value)));
  }
  const pick = next => { now = {...now, ...next}; hex = hsvToHex(now); show(); onInput(hex); };
  const at = event => {
    const box = shades.getBoundingClientRect();
    if (!box.width || !box.height) return;
    pick({s: within((event.clientX - box.left) / box.width), v: 1 - within((event.clientY - box.top) / box.height)});
  };
  shades.addEventListener('pointerdown', event => {
    if (event.button) return;
    event.preventDefault();
    shades.setPointerCapture?.(event.pointerId);
    thumb.focus({preventScroll: true});
    at(event);
  });
  shades.addEventListener('pointermove', event => { if (shades.hasPointerCapture?.(event.pointerId)) at(event); });
  // Arrows move the shade by 1%, with Shift by 10%.
  thumb.addEventListener('keydown', event => {
    const step = event.shiftKey ? 0.1 : 0.01;
    const [s, v] = {ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, step], ArrowDown: [0, -step]}[event.key] || [];
    if (s === undefined) return;
    event.preventDefault();
    pick({s: within(now.s + s), v: within(now.v + v)});
  });
  hue.addEventListener('input', () => pick({h: Number(hue.value)}));
  code.addEventListener('input', () => {
    const next = readHex(code.value);
    if (next && next !== hex) { hex = next; now = hexToHsv(hex, now); show({typing: true}); onInput(hex); }
    else code.setAttribute('aria-invalid', String(!next));
  });
  code.addEventListener('change', () => show());
  show();
  return {element, setValue(next) {
    const read = readHex(next);
    if (read && read !== hex) { hex = read; now = hexToHsv(hex, now); show(); }
  }};
}

/** The picker in a popover by `anchor`; returns the popover ({element, place, close}). */
export function openColourPicker({anchor, value, label = 'Colour', onInput, onClose = () => {}}) {
  const picker = createColourPicker({value, label, onInput});
  const popover = openPopover({anchor, content: picker.element, label, placement: 'auto', width: 264, align: 'end',
    onClose() {
      if (popover.element.contains(document.activeElement)) anchor.focus({preventScroll: true});
      onClose();
    }});
  // Placed again once its look applies, then the shade takes the focus.
  loadStyle(CSS).done.then(() => {
    popover.place();
    picker.element.querySelector('.colour-thumb').focus({preventScroll: true});
  }, () => {});
  return popover;
}

/** A field of a setting row that holds one colour: it shows it, and pressing it opens the picker. onInput(hex) runs
 *  at every step, onChange(hex) once the picker closes with another colour. */
export function createColourField({value = '#000000', label = 'Colour', disabled = false, onInput = () => {}, onChange = () => {}} = {}) {
  loadStyle(CSS);
  const element = Object.assign(node('button', 'ac-input colour-field'), {type: 'button', title: label, disabled});
  element.setAttribute('aria-label', label);
  element.setAttribute('aria-haspopup', 'dialog');
  let current = readHex(value) || '#000000', popover = null;
  const show = () => element.style.setProperty('--colour', current);
  element.addEventListener('click', event => {
    requestTouchVibration(event);
    if (popover) { popover.close(); return; }
    const before = current;
    popover = openColourPicker({anchor: element, value: current, label,
      onInput(hex) { current = hex; show(); onInput(hex); },
      onClose() { popover = null; if (current !== before) onChange(current); }});
  });
  show();
  return {element, input: element, getValue: () => current, setValue: next => { current = readHex(next) || current; show(); },
    setDisabled: off => { element.disabled = !!off; }};
}
