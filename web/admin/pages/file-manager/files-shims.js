'use strict';

import { openPopover } from '../../../components/popover/popover.js';
import { pushBackHandler } from '../../../shell/history-back.js';
// The shared copy falls back to a hidden textarea on plain-HTTP pages (phones on the LAN).
export { copyText } from '../../../components/models/clipboard.js';
export { makeCarousel } from '../../../components/carousel/carousel.js';

let menu = null;
let releaseBack = null;

export function authHeaders() {
  const token = window.__v3FilesCsrf || '';
  return token ? {'x-csrf-token': token} : {};
}
export function isAdmin() { return window.__v3FilesAdmin === true; }
export function apiPath(path) { return path; }
export function _esc(value) {
  return String(value ?? '').replace(/[&<>"']/g, ch => ({
    '&':'&amp;', '<':'&lt;', '>':'&gt;', '"':'&quot;', "'":'&#39;'
  })[ch]);
}
export function _refreshLucideIcons() {
  window.lucide?.createIcons?.();
}
/** Closes the menu; keepBack leaves the back press claimed when the same menu is only repainted. */
export function closeFloatingMenu(keepBack = false) {
  if (!keepBack && releaseBack) { const release = releaseBack; releaseBack = null; release(); }
  const open = menu;
  menu = null;
  // The fading panel must not still count as the open menu.
  open?.element.querySelector('#files-floating-menu')?.removeAttribute('id');
  open?.close();
}
export function openFloatingMenu(items, top, left) {
  // A repaint replaces the same menu, so the claim it already holds carries over.
  const claimed = Boolean(releaseBack);
  closeFloatingMenu(true);
  if (!claimed) releaseBack = pushBackHandler(() => { closeFloatingMenu(); return true; });
  const host = document.createElement('div');
  host.className = 'popover-menu';
  host.id = 'files-floating-menu';
  for (const item of items.filter(entry => !/production/i.test(entry.label || ''))) {
    if (item.separator) {
      // No divider first, or after another where a left-out entry stood between them.
      if (!host.lastElementChild || host.lastElementChild.className === 'popover-sep') continue;
      const line = document.createElement('div');
      line.className = 'popover-sep';
      host.append(line);
      continue;
    }
    if (item.info) {
      const row = document.createElement('div');
      row.className = 'popover-text';
      if (item.id) row.id = item.id;
      row.textContent = item.label || '';
      host.append(row);
      continue;
    }
    if (item.field) {
      const wrap = document.createElement('div');
      wrap.className = 'popover-field';
      const label = document.createElement('label');
      label.textContent = item.label || '';
      const input = document.createElement('input');
      input.className = 'ac-input';
      input.type = item.fieldType || 'text';
      input.value = item.value || '';
      input.placeholder = item.placeholder || '';
      input.autocomplete = 'off';
      input.spellcheck = false;
      if (item.fieldKey) input.dataset.field = item.fieldKey;
      input.addEventListener('input', () => item.onInput?.(input.value));
      input.addEventListener('change', () => item.onSave?.(input.value));
      input.addEventListener('keydown', event => {
        if (event.key === 'Enter') {
          event.preventDefault();
          item.onSave?.(input.value);
          input.blur();
        }
      });
      wrap.append(label, input);
      host.append(wrap);
      continue;
    }
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'popover-item' + (item.danger ? ' is-danger' : '') +
      (item.checked ? ' is-checked' : '');
    button.setAttribute('role', 'menuitem');
    button.disabled = !!item.disabled;
    if (item.title) button.title = item.title;
    const icon = document.createElement('i');
    icon.setAttribute('data-lucide', item.icon || 'circle');
    icon.className = 'lucide-icon popover-icon';
    const label = document.createElement('span');
    label.textContent = item.label || '';
    const check = document.createElement('span');
    check.className = 'popover-check';
    check.textContent = '✓';
    button.append(icon, label, check);
    button.addEventListener('click', event => {
      event.stopPropagation();
      closeFloatingMenu();
      item.action?.();
    });
    host.append(button);
  }
  const shown = openPopover({ point: { x: left, y: top }, content: host, label: 'File actions', role: 'menu', width: null, closeOnScroll: true, onClose: () => { if (menu === shown) closeFloatingMenu(); } });
  menu = shown;
  _refreshLucideIcons();
}
function key(primary, fallback) { return 'v3:file-manager:' + (primary || fallback); }
export function kvRead(primary, fallback) {
  try { return JSON.parse(localStorage.getItem(key(primary, fallback))); } catch { return null; }
}
export function kvWrite(primary, fallback, value) {
  try { localStorage.setItem(key(primary, fallback), JSON.stringify(value)); } catch {}
}
export function kvDelete(primary, fallback) {
  try { localStorage.removeItem(key(primary, fallback)); } catch {}
}
