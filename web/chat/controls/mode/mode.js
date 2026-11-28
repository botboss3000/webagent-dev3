// Mode: the composer's execution-mode control. The button shows the session's current mode; a
// press opens a pop-out panel listing every mode the server permits, replacing the old footer
// button that cycled through them. It reads and writes through the session's client
// (surface.chatClient, set by chat/session/session.js) and the open session (data-session).
// The composer rebuilds its buttons when it switches idle/active, so the label is repainted
// from a module-level cache and the open panel holds the composer active (data-hold-active).

import { icon } from '../../../components/icon/icon.js';

const CSS = new URL('./mode.css', import.meta.url).href;

let cache = { session: '', state: null };
let panel = null;

function surfaceOf(button) {
  return button.closest('[data-session]');
}

function label(state) {
  return state?.execution_modes?.find((mode) => mode.id === state.mode.execution_mode)?.label || 'Mode';
}

function paint(button) {
  const text = button.querySelector('.mode-label');
  if (text) text.textContent = label(cache.state);
  button.title = cache.state?.execution_modes?.find((mode) => mode.id === cache.state.mode.execution_mode)?.description || 'Choose mode';
}

async function load(button) {
  const surface = surfaceOf(button);
  const client = surface?.chatClient;
  const session = surface?.dataset.session;
  if (!client || !session) return null;
  const data = await client.controls(session);
  cache = { session, state: data };
  return data;
}

function close() {
  if (!panel) return;
  const closing = panel;
  panel = null;
  closing.element.classList.remove('is-open');
  closing.host.removeAttribute('data-hold-active');
  closing.button.setAttribute('aria-expanded', 'false');
  document.removeEventListener('pointerdown', closing.outside, true);
  document.removeEventListener('keydown', closing.keys, true);
  setTimeout(() => closing.element.remove(), 300);
}

async function choose(button, mode, state) {
  const surface = surfaceOf(button);
  const session = surface.dataset.session;
  // Entering Auto needs a second press, as the old footer asked for confirmation.
  const confirmation = mode.id === 'auto' && state.confirm_auto_mode !== false;
  if (confirmation && !panel.confirming) {
    panel.confirming = mode.id;
    panel.element.querySelector(`[data-mode="${mode.id}"] .mode-note`).textContent = 'Press again to confirm this mode.';
    panel.element.querySelector(`[data-mode="${mode.id}"]`).classList.add('is-confirm');
    return;
  }
  close();
  try {
    await surface.chatClient.mode(session, { mode: mode.id, expected_revision: state.mode.revision, confirm_write: confirmation });
    await load(button);
  } catch (error) {
    surface.dispatchEvent(new CustomEvent('chat:note', { bubbles: true, detail: { message: error.message } }));
    await load(button).catch(() => {});
  }
  for (const live of document.querySelectorAll('.composer-btn-mode')) paint(live);
}

async function open(button) {
  if (panel) return close();
  const state = await load(button).catch(() => null);
  if (!state?.execution_modes?.length) return;
  paint(button);
  const host = button.closest('#composer') || button.closest('.composer-surface')?.parentElement || button.parentElement;
  const element = document.createElement('ul');
  element.className = 'mode-panel';
  element.setAttribute('role', 'listbox');
  element.setAttribute('aria-label', 'Mode');
  for (const mode of state.execution_modes) {
    const item = document.createElement('li');
    const choice = document.createElement('button');
    choice.type = 'button';
    choice.dataset.mode = mode.id;
    choice.setAttribute('role', 'option');
    choice.setAttribute('aria-selected', String(mode.id === state.mode.execution_mode));
    choice.innerHTML = '<span class="mode-name"></span><span class="mode-note"></span>';
    choice.querySelector('.mode-name').textContent = mode.label;
    choice.querySelector('.mode-note').textContent = mode.description || '';
    choice.addEventListener('click', () => void choose(button, mode, state));
    item.append(choice);
    element.append(item);
  }
  document.body.append(element);
  const rect = button.getBoundingClientRect();
  element.style.left = `${Math.max(12, Math.min(rect.left, window.innerWidth - element.offsetWidth - 12))}px`;
  element.style.bottom = `${window.innerHeight - rect.top + 12}px`;
  host.setAttribute('data-hold-active', '');
  button.setAttribute('aria-expanded', 'true');
  const outside = (event) => { if (!element.contains(event.target) && !button.contains(event.target)) close(); };
  const keys = (event) => { if (event.key === 'Escape') { event.stopPropagation(); close(); } };
  document.addEventListener('pointerdown', outside, true);
  document.addEventListener('keydown', keys, true);
  panel = { element, host, button, outside, keys, confirming: '' };
  requestAnimationFrame(() => element.classList.add('is-open'));
}

export function create() {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-mode';
  button.setAttribute('aria-haspopup', 'listbox');
  button.setAttribute('aria-expanded', 'false');
  button.innerHTML = '<span class="mode-label"></span><span class="mode-chevron">' + icon('chevron', 14) + '</span>';
  paint(button);
  button.addEventListener('click', () => void open(button));
  // Fresh buttons (after a composer rebuild) show the cached mode at once; the first one loads it.
  if (!cache.state) queueMicrotask(() => void load(button).then(() => paint(button)).catch(() => {}));
  return button;
}
