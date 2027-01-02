'use strict';

// The list every dropdown in the app opens: any <select> keeps being a native select (its value,
// options and change event are the browser's own), but pressing it opens the app's list, joined to
// the field, instead of the browser's or the device's menu.
//
//   installSelectLists()   // a page calls this once; every select on it, now or added later
//   joinList(select)       // one select; returns {close}. With {onRefused(value)} a disabled option can
//                          // still be reached and pressed: the value stays and the caller says why.
//                          // With {action: {icon, label(words), run(value, button), closed()}} each
//                          // row carries a small button at its end (ArrowRight presses the active one).
//
// A select with `multiple`, a `size` above 1 or data-native-list keeps the browser's own menu.
// The styles load by themselves, so a page needs no stylesheet link.

import { wearLook } from '../appearance/panel-look.js';
import { loadStyle } from '../popover/load-style.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';

const CSS = new URL('./select-list.css', import.meta.url).href;
const loadLook = () => loadStyle(CSS);
const lists = new WeakMap();
const EDGE = 8;
const TAP_SLOP = 10;
// Counts the opened lists, for ids of their own.
let opened = 0;

const node = (className, text = '') => {
  const element = document.createElement('div');
  element.className = className;
  if (text) element.textContent = text;
  return element;
};

const wants = select => !select.multiple && !(select.size > 1) && !('nativeList' in select.dataset);

/** The field's name for the list: its aria-label, else its label's own words. */
function nameOf(input) {
  const own = input.getAttribute('aria-label');
  if (own) return own;
  const label = input.labels?.[0];
  return label ? [...label.childNodes].filter(part => part !== input && !part.contains(input)).map(part => part.textContent).join(' ').trim() : '';
}

export function joinList(input, {onRefused, action} = {}) {
  if (lists.has(input)) return lists.get(input);
  input.setAttribute('aria-haspopup', 'listbox');
  input.setAttribute('aria-expanded', 'false');

  let panel = null;
  let rows = [];
  let active = -1;
  let typed = '';
  let typedAt = 0;
  const off = option => option.disabled || (option.parentElement?.localName === 'optgroup' && option.parentElement.disabled);
  const items = () => [...input.options].filter(option => !option.hidden);
  const chosen = () => items().indexOf(input.options[input.selectedIndex]);
  const highlight = index => {
    active = index;
    if (!panel) return;
    rows.forEach((row, i) => row.classList.toggle('is-active', i === index));
    // Scroll only the list itself: scrollIntoView would also scroll the page (its scroll closes
    // the list) while the panel is first placed, before its own stylesheet has loaded.
    if (panel && rows[index]) {
      const box = panel.getBoundingClientRect(), row = rows[index].getBoundingClientRect();
      if (row.top < box.top) panel.scrollTop -= box.top - row.top;
      else if (row.bottom > box.bottom) panel.scrollTop += row.bottom - box.bottom;
    }
    // The focus stays on the field, so a screen reader is told which row the arrows reached.
    if (rows[index]) input.setAttribute('aria-activedescendant', rows[index].id);
  };
  const choose = index => {
    const option = items()[index];
    if (option && off(option)) { if (onRefused) { close(true); onRefused(option.value); } return; }
    close(true);
    if (!option || option.selected) return;
    option.selected = true;
    input.dispatchEvent(new Event('input', {bubbles: true}));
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
    const from = panel ? active : chosen();
    const start = repeat ? from + 1 : Math.max(from, 0);
    for (let step = 0; step < list.length; step += 1) {
      const index = (start + step) % list.length;
      if ((onRefused || !off(list[index])) && list[index].textContent.trim().toLowerCase().startsWith(prefix)) {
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
  // A field whose words end at the right has a list that does too, and that grows to the left.
  const fromRight = () => getComputedStyle(input).textAlign === 'right';
  const place = () => {
    const rect = input.getBoundingClientRect();
    const below = window.innerHeight - rect.bottom - EDGE;
    const up = below < Math.min(panel.scrollHeight, 200) && rect.top > below;
    unjoin();
    join(up ? 'above' : 'below');
    panel.dataset.placement = input.dataset.open = up ? 'above' : 'below';
    const tall = Math.max(120, (up ? rect.top : below) - EDGE);
    panel.style.maxHeight = tall + 'px';
    // As wide as the field, or wider where an option needs it, kept inside the window. A corner
    // that reaches past the field is rounded.
    panel.style.width = 'max-content';
    const needs = panel.offsetWidth + (panel.scrollHeight > tall ? 10 : 0);
    const width = Math.max(rect.width, Math.min(needs, window.innerWidth - 2 * EDGE));
    const left = width > rect.width ? Math.max(EDGE, Math.min(fromRight() ? rect.right - width : rect.left, window.innerWidth - EDGE - width)) : rect.left;
    panel.style.width = width + 'px';
    panel.style.left = left + 'px';
    panel.style.setProperty('--ctl-select-join-l', left < rect.left - 1 ? '6px' : '0px');
    panel.style.setProperty('--ctl-select-join-r', left + width > rect.right + 1 ? '6px' : '0px');
    panel.style.top = up ? '' : rect.bottom - 1 + 'px';
    panel.style.bottom = up ? window.innerHeight - rect.top - 1 + 'px' : '';
  };
  const outside = event => { if (event.target !== input && !panel?.contains(event.target)) close(); };
  // Only a box the field is in moves the field; a chat scrolling beside it leaves the list open.
  const reflow = event => { if (!event.target.contains || event.target.contains(input)) close(); };
  const shut = () => close();
  function open() {
    if (panel || input.matches(':disabled')) return;
    const look = loadLook();
    const small = input.classList.contains('ac-input-sm');
    panel = node('ctl-select-panel' + (small ? ' ctl-select-panel-sm' : ''));
    if (!input.classList.contains('ac-input')) panel.style.fontSize = getComputedStyle(input).fontSize;
    if (fromRight()) panel.style.textAlign = 'right';
    panel.setAttribute('role', 'listbox');
    const label = nameOf(input);
    if (label) panel.setAttribute('aria-label', label);
    panel.id = 'ctl-select-' + (opened += 1);
    input.setAttribute('aria-controls', panel.id);
    let group = null;
    rows = items().map((option, index) => {
      const parent = option.parentElement;
      if (parent !== group) { group = parent; if (parent.localName === 'optgroup') panel.append(node('ctl-select-group', parent.label)); }
      const words = option.label || option.textContent;
      const row = node('ctl-select-option', action ? '' : words);
      if (action) {
        // The row's own button (for example a preview); pressing it does not choose the option.
        const button = document.createElement('button');
        button.type = 'button';
        button.tabIndex = -1;
        button.className = 'ctl-select-action';
        button.innerHTML = action.icon;
        button.setAttribute('aria-label', action.label(words));
        button.addEventListener('click', event => { event.stopPropagation(); requestTouchVibration(event); action.run(option.value, button); });
        row.classList.add('has-action');
        row.append(node('ctl-select-words', words), button);
      }
      row.setAttribute('role', 'option');
      row.setAttribute('aria-selected', String(option.selected));
      row.id = panel.id + '-' + index;
      if (off(option)) row.setAttribute('aria-disabled', 'true');
      if (off(option) && onRefused) row.classList.add('is-explained');
      row.addEventListener('pointerdown', event => event.preventDefault());
      row.addEventListener('click', event => { event.stopPropagation(); requestTouchVibration(event); choose(index); });
      row.addEventListener('pointermove', () => { if (active !== index) highlight(index); });
      panel.append(row);
      return row;
    });
    // The list stands outside the field's row, so the line and fill of a field in use come along.
    const style = getComputedStyle(input), line = style.getPropertyValue('--field-focus').trim(), fill = style.getPropertyValue('--field-lit').trim();
    if (line) panel.style.setProperty('--ctl-select-line', line);
    if (line === 'transparent' && fill) { panel.style.setProperty('--ctl-select-fill', fill); panel.classList.add('is-filled'); }
    wearLook(panel, input, 'small');
    // Inside a dialog or a popover the list belongs to it: outside it would open behind it, and a
    // press in the list would close it. As a popover of its own it is above everything there.
    const top = input.closest('dialog[open], [popover]');
    (top || document.body).append(panel);
    if (top && panel.showPopover) { panel.popover = 'manual'; panel.showPopover(); }
    place();
    // Unseen until its stylesheet applies (normally long before the first list opens).
    if (!look.ready) {
      panel.style.visibility = 'hidden';
      look.done.then(() => { if (panel) { panel.style.visibility = ''; place(); } }, () => { if (panel) close(); });
    }
    highlight(chosen());
    input.setAttribute('aria-expanded', 'true');
    document.addEventListener('pointerdown', outside, true);
    window.addEventListener('scroll', reflow, true);
    window.addEventListener('resize', shut);
  }
  function close(keepFocus = false) {
    if (!panel) return;
    panel.remove();
    panel = null;
    action?.closed?.();
    rows = [];
    unjoin();
    delete input.dataset.open;
    input.setAttribute('aria-expanded', 'false');
    input.removeAttribute('aria-controls');
    input.removeAttribute('aria-activedescendant');
    document.removeEventListener('pointerdown', outside, true);
    window.removeEventListener('scroll', reflow, true);
    window.removeEventListener('resize', shut);
    if (keepFocus) input.focus({preventScroll: true});
  }
  // Stop the browser's own menu: pressing the field opens (or closes) the app's list instead.
  const press = event => {
    if (event.button > 0 || input.matches(':disabled') || !wants(input)) return;
    event.preventDefault();
    // Focusing a field in a sticky bar can scroll the page, and a scroll closes the list.
    input.focus({preventScroll: true});
    if (panel) close(); else open();
  };
  input.addEventListener('mousedown', press);
  // A touch opens the list when it lifts, so a swipe that starts on a dropdown still scrolls the page.
  let touch = null;
  input.addEventListener('touchstart', event => {
    touch = event.touches.length === 1 ? {x: event.touches[0].clientX, y: event.touches[0].clientY} : null;
  }, {passive: true});
  input.addEventListener('touchmove', event => {
    const at = event.touches[0];
    if (touch && Math.hypot(at.clientX - touch.x, at.clientY - touch.y) > TAP_SLOP) touch = null;
  }, {passive: true});
  input.addEventListener('touchcancel', () => { touch = null; });
  input.addEventListener('touchend', event => {
    if (!touch) return;
    touch = null;
    if (!input.matches(':disabled') && wants(input)) requestTouchVibration({pointerType: 'touch'});
    press(event);
  }, {passive: false});
  input.addEventListener('blur', () => setTimeout(() => { if (document.activeElement !== input) close(); }));
  input.addEventListener('keydown', event => {
    if (!wants(input)) return;
    const list = items(), count = list.length;
    // Only the list closes, not also the subpage or drawer the field is in.
    if (event.key === 'Escape' && panel) { close(true); event.preventDefault(); event.stopPropagation(); }
    else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      if (!panel) { open(); return; }
      const step = event.key === 'ArrowDown' ? 1 : count - 1;
      for (let next = (Math.max(active, 0) + step) % count, tries = 0; tries < count; next = (next + step) % count, tries += 1) if (onRefused || !off(list[next])) { highlight(next); break; }
    } else if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); if (panel) choose(active); else open(); }
    else if (event.key === 'ArrowRight' && panel && action) { event.preventDefault(); rows[active]?.querySelector('.ctl-select-action').click(); }
    else if (event.key === 'Tab') close();
    else if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
      event.preventDefault();
      typeAhead(event.key);
    }
  });
  const list = {close};
  lists.set(input, list);
  return list;
}

let installed = false;
/** Gives every select on the page the app's list, those added later included. */
export function installSelectLists() {
  if (installed) return;
  installed = true;
  loadLook();
  const all = document.getElementsByTagName('select');
  const join = () => { for (const select of all) if (!lists.has(select) && wants(select)) joinList(select); };
  join();
  new MutationObserver(join).observe(document.documentElement, {childList: true, subtree: true});
}
