// Mode: the composer's execution-mode control. The button shows the session's current mode; a
// press opens a pop-out panel listing every mode the server permits, replacing the old footer
// button that cycled through them. The panel is the shared Popover component (components/popover). It reads and writes through the session's client
// (surface.chatClient, set by chat/session/session.js) and the open session (data-session).
// The composer rebuilds its buttons when it switches idle/active, so the label is repainted
// from a module-level cache, one entry per session (a page can hold two chats), and the open
// panel holds the composer active (data-hold-active).

import { icon } from '../../../components/icon/icon.js';
import { openPopover } from '../../../components/popover/popover.js';
import { backAnswered, pushBackHandler } from '../../../shell/history-back.js';
import { optionList, optionRow } from '../chat-options/panel.js';

const CSS = new URL('./mode.css', import.meta.url).href;

const cache = new Map(); // session id -> its controls state
let panel = null;

function surfaceOf(button) {
  return button.closest('[data-session]');
}

function label(state) {
  return state?.execution_modes?.find((mode) => mode.id === state.mode.execution_mode)?.label || 'Mode';
}

function paint(button) {
  const state = cache.get(surfaceOf(button)?.dataset.session) || null;
  const text = button.querySelector('.mode-label');
  if (text) text.textContent = label(state);
  button.title = state?.execution_modes?.find((mode) => mode.id === state.mode.execution_mode)?.description || 'Choose mode';
}

async function load(button) {
  const surface = surfaceOf(button);
  const client = surface?.chatClient;
  const session = surface?.dataset.session;
  if (!client || !session) return null;
  const data = await client.controls(session);
  cache.set(session, data);
  return data;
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
  panel.close();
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
  if (panel) return panel.close();
  const state = await load(button).catch(() => null);
  if (!state?.execution_modes?.length) return;
  paint(button);
  const host = button.closest('#composer') || button.closest('.composer-surface')?.parentElement || button.parentElement;
  const list = document.createElement('ul');
  list.className = 'mode-list';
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
    list.append(item);
  }
  host.setAttribute('data-hold-active', '');
  // The phone's back press closes the panel before it leaves the chat.
  let releaseBack = null;
  const popover = openPopover({
    anchor: button, content: list, label: 'Mode', role: 'listbox',
    onClose: () => {
      host.removeAttribute('data-hold-active');
      panel = null;
      const back = releaseBack;
      releaseBack = null;
      back?.();
    },
  });
  panel = { close: () => popover.close(), element: list, confirming: '' };
  if (backAnswered()) releaseBack = pushBackHandler(() => { releaseBack = null; popover.close(); return true; });
}

// A newly attached session (chat:session from chat/session/session.js) reloads every mode label;
// a button made before any session was attached otherwise keeps the placeholder.
document.addEventListener('chat:session', (event) => {
  for (const live of event.target.querySelectorAll?.('.composer-btn-mode') || []) {
    void load(live).then(() => paint(live)).catch(() => {});
  }
});

/** The Chat options row: the current mode; a tap lists the permitted modes under Back. */
export async function panelItem(context) {
  const state = await context.state().catch(() => null);
  if (!state?.execution_modes?.length || !context.client?.mode) return null;
  return optionRow({
    glyph: icon('shield', 18),
    label: 'Mode',
    value: label(state),
    chevron: true,
    onClick: () => {
      let confirming = '';
      const list = optionList(state.execution_modes.map((mode) => ({
        id: mode.id,
        name: mode.label,
        note: mode.description || '',
        selected: mode.id === state.mode.execution_mode,
      })), async (choice, button) => {
        // Entering Auto needs a second press, as the bar's mode list asks.
        const confirmation = choice.id === 'auto' && state.confirm_auto_mode !== false;
        if (confirmation && confirming !== choice.id) {
          confirming = choice.id;
          button.classList.add('is-confirm');
          button.querySelector('.option-note').textContent = 'Press again to confirm this mode.';
          return;
        }
        try {
          await context.client.mode(context.session, { mode: choice.id, expected_revision: state.mode.revision, confirm_write: confirmation });
        } catch (error) {
          context.note(error.message);
        }
        context.invalidate();
        const fresh = await context.state().catch(() => null);
        if (fresh) cache.set(context.session, fresh);
        for (const live of document.querySelectorAll('.composer-btn-mode')) paint(live);
        await context.back();
      });
      context.push('Mode', list);
    },
  });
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
  // The button is not in the page yet, so the first load waits a tick to find its chat.
  setTimeout(() => { if (!cache.has(surfaceOf(button)?.dataset.session)) void load(button).then(() => paint(button)).catch(() => {}); }, 50);
  return button;
}
