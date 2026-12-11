// The Chat options panel: a popover of rows that other controls supply (their panelItem()), able
// to drill into one row's list (a view with Back) and return. The Chat options button and the
// Models bar button both open it. Rows read the open session's controls once per open through
// context.state(), so several rows share one request.

import { icon } from '../../../components/icon/icon.js';
import { openPopover } from '../../../components/popover/popover.js';
import { backAnswered, pushBackHandler } from '../../../shell/history-back.js';

const CSS = new URL('./chat-options.css', import.meta.url).href;
if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));

/** One panel row: an icon, a label, the current value and a chevron when it opens a list. */
export function optionRow({ glyph = '', label, value = '', chevron = false, onClick }) {
  const row = document.createElement('button');
  row.type = 'button';
  row.className = 'chat-options-row';
  row.innerHTML = '<span class="chat-options-row-icon"></span><span class="chat-options-row-label"></span><span class="chat-options-row-value"></span>';
  row.querySelector('.chat-options-row-icon').innerHTML = glyph;
  row.querySelector('.chat-options-row-label').textContent = label;
  row.querySelector('.chat-options-row-value').textContent = value;
  if (chevron) row.insertAdjacentHTML('beforeend', `<span class="chat-options-row-chevron">${icon('chevron', 14)}</span>`);
  row.addEventListener('click', onClick);
  return row;
}

/** A list of choices for a drilled-in view: each has a name, an optional note and a selected mark. */
export function optionList(choices, pick) {
  const list = document.createElement('ul');
  list.className = 'chat-options-list';
  list.setAttribute('role', 'listbox');
  for (const choice of choices) {
    const item = document.createElement('li');
    const button = document.createElement('button');
    button.type = 'button';
    button.dataset.choice = choice.id;
    button.disabled = choice.disabled === true;
    button.setAttribute('role', 'option');
    button.setAttribute('aria-selected', String(choice.selected === true));
    button.innerHTML = '<span class="option-name"></span><span class="option-note"></span>';
    button.querySelector('.option-name').textContent = choice.name;
    button.querySelector('.option-note').textContent = choice.note || '';
    button.addEventListener('click', () => pick(choice, button));
    item.append(button);
    list.append(item);
  }
  return list;
}

/* Opens the panel beside `anchor`. `build(context)` returns the root view's rows (nodes, or
   null for a row that has nothing to show); an empty root opens nothing. */
export async function openOptionsPanel({ anchor, label, build, onClose = () => {} }) {
  const host = anchor.closest('#composer') || anchor.parentElement;
  const surface = anchor.closest('[data-session]');
  const content = document.createElement('div');
  content.className = 'chat-options-panel';
  let state = null;
  let popover = null;
  // A phone's back press closes one level at a time: a drilled-in list first, then the panel.
  // Each open level owns a history entry, claimed only where the app shell answers back presses.
  let rootBack = null;
  let levelBack = null;
  let inLevel = false;
  const claim = (handler) => (backAnswered() ? pushBackHandler(handler) : null);
  const context = {
    anchor,
    surface,
    client: surface?.chatClient || null,
    session: surface?.dataset.session || '',
    // The session's controls (GET /sessions/{id}/controls), read once until invalidated.
    state() {
      state ||= context.client && context.session
        ? context.client.controls(context.session).catch((error) => { state = null; throw error; })
        : Promise.resolve(null);
      return state;
    },
    invalidate() { state = null; },
    // Shows one row's list in place of the root, under a Back button unless `back: false` (the
    // view then draws its own header; a phone's back press and Escape still return).
    push(title, body, { back: withBack = true } = {}) {
      const view = document.createElement('div');
      view.className = 'chat-options-view';
      view.setAttribute('aria-label', title);
      levelBack ||= claim(() => { levelBack = null; void showRoot(); return true; });
      inLevel = true;
      if (!withBack) {
        view.append(body);
        content.replaceChildren(view);
        return;
      }
      const head = document.createElement('div');
      head.className = 'chat-options-head';
      const back = document.createElement('button');
      back.type = 'button';
      back.className = 'chat-options-back';
      back.setAttribute('aria-label', 'Back');
      back.innerHTML = icon('chevron', 16);
      back.addEventListener('click', () => void context.back());
      const name = document.createElement('span');
      name.textContent = title;
      head.append(back, name);
      view.append(head, body);
      content.replaceChildren(view);
    },
    back() {
      const release = levelBack;
      levelBack = null;
      release?.();
      return showRoot();
    },
    close: () => popover?.close(),
    note(message) {
      (surface || anchor).dispatchEvent(new CustomEvent('chat:note', { bubbles: true, detail: { message } }));
    },
  };
  async function showRoot() {
    inLevel = false;
    const rows = (await build(context)).filter(Boolean);
    const view = document.createElement('div');
    view.className = 'chat-options-view';
    view.append(...rows);
    content.replaceChildren(view);
    return rows.length;
  }
  // The open panel holds the composer active, so a tap on an idle bar settles into its active
  // shape first; the panel opens once that glide ends, beside where the button came to rest.
  // Only finite animations are waited for: the subtree also holds loops (the context ring spins
  // while the session is live) whose finished promise never settles, which held the panel back
  // until something else tore the animation down. The timer caps a paused or otherwise stuck one.
  const settled = (animation) => {
    const timing = animation.effect?.getTiming?.();
    if (timing && timing.iterations === Infinity) return null;
    return animation.finished.catch(() => {});
  };
  host.setAttribute('data-hold-active', '');
  const release = () => host.removeAttribute('data-hold-active');
  let shown = 0;
  try {
    shown = await showRoot();
    await new Promise((resolve) => requestAnimationFrame(resolve));
    const waits = host.getAnimations({ subtree: true }).map(settled).filter(Boolean);
    await Promise.race([
      Promise.all(waits),
      new Promise((resolve) => setTimeout(resolve, 400)),
    ]);
  } catch (error) {
    release();
    throw error;
  }
  if (!shown || !anchor.isConnected) {
    release();
    return null;
  }
  // Escape in a drilled-in list returns to the panel's rows; on the rows it closes the panel.
  // It listens on window in capture so it runs before the popover's own Escape handler.
  const stepBack = (event) => {
    // With a dropdown's list open, Escape closes only that list.
    if (event.key !== 'Escape' || !inLevel || document.querySelector('.ctl-select-panel')) return;
    event.preventDefault();
    event.stopPropagation();
    void context.back();
  };
  window.addEventListener('keydown', stepBack, true);
  popover = openPopover({
    anchor, content, label, role: 'dialog', width: 288,
    onClose: () => {
      window.removeEventListener('keydown', stepBack, true);
      release();
      const level = levelBack;
      const root = rootBack;
      levelBack = null;
      rootBack = null;
      level?.();
      root?.();
      onClose();
    },
  });
  rootBack = claim(() => { rootBack = null; popover?.close(); return true; });
  return popover;
}
