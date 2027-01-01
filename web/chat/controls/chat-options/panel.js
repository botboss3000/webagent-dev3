// The Chat options panel: rows that other controls supply (their panelItem()), able to drill
// into one row's view (a list under Back) and return. The Chat options button and the Models bar
// button both open it. Rows read the open session's controls once per open through
// context.state(), so several rows share one request.
// On the desktop it is a popover beside the button. In a mobile mount (the phone's chat page,
// data-profile="mobile") it is a sheet rising from the chat's lower edge, the shared shelf's
// bottom side: a grip to drag it down, the rows, and every row's view drilled in place, the
// session details sections included (context.kind tells a row which it is in).

import { icon } from '../../../components/icon/icon.js';
import { openPopover } from '../../../components/popover/popover.js';
import { motion } from '../../../components/motion/motion.js';
import { createShelf } from '../../../components/shelf/shelf.js';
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

/** Whether `anchor` sits in a mobile mount of the chat, where the panel opens as a bottom sheet. */
export function inMobileMount(anchor) {
  return anchor?.closest?.('[data-profile]')?.dataset.profile === 'mobile';
}

const reducedMotion = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;

/* The phone's sheet: the shared shelf's bottom side inside the chat card, a grip on top that
   drags it down, `content` below it scrolling within the sheet's height cap. A tap on the dimmed
   chat above it, Escape or the grip's drag closes it. Returns { element, close() }. */
function openSheet({ anchor, content, label, onClose }) {
  const container = anchor.closest('.chat-surface');
  const backdrop = document.createElement('div');
  backdrop.className = 'chat-options-sheet-backdrop';
  const panel = document.createElement('div');
  panel.className = 'chat-options-sheet';
  panel.setAttribute('role', 'dialog');
  panel.setAttribute('aria-modal', 'true');
  if (label) panel.setAttribute('aria-label', label);
  const grip = document.createElement('div');
  grip.className = 'chat-options-sheet-grip';
  grip.innerHTML = '<span aria-hidden="true"></span>';
  const body = document.createElement('div');
  body.className = 'chat-options-sheet-body';
  body.append(content);
  panel.append(grip, body);
  // Pressing inside the sheet keeps focus where it is (a panel field keeps its own focus).
  panel.addEventListener('mousedown', (event) => { if (!event.target.closest('input, textarea, select, [contenteditable]')) event.preventDefault(); });
  let closed = false;
  const sheet = {
    element: panel,
    body,
    close() {
      if (closed) return;
      closed = true;
      anchor.setAttribute('aria-expanded', 'false');
      document.removeEventListener('keydown', keys, true);
      shelf.close();
      onClose();
    },
  };
  // `swipe` joins the edge-swipe helper: a sheet opened by a swipe up from the chat's lower edge
  // (chat-options.js) follows the finger up and settles open, or back down if the finger turns.
  const shelf = createShelf({ side: 'bottom', panel, backdrop, grip, onDragClose: () => sheet.close(), swipe: { close: () => sheet.close() } });
  // A tap on the dimmed chat only closes the sheet; it never presses what is under it.
  backdrop.addEventListener('click', (event) => { event.preventDefault(); event.stopPropagation(); sheet.close(); });
  // Escape with a dropdown's list open closes only that list.
  const keys = (event) => { if (event.key === 'Escape' && !document.querySelector('.ctl-select-panel')) { event.stopPropagation(); sheet.close(); } };
  document.addEventListener('keydown', keys, true);
  // The phone's keyboard goes down: the sheet takes the lower part of the screen it would cover.
  const field = document.activeElement;
  if (field && container?.contains(field) && field.matches?.('input, textarea, [contenteditable]')) field.blur();
  anchor.setAttribute('aria-expanded', 'true');
  shelf.open(container);
  return sheet;
}

/* Opens the panel beside `anchor` (a popover), or in a mobile mount as a bottom sheet unless
   `phoneSurface` is "popover". `build(context)` returns the root view's rows (nodes, or null for
   a row that has nothing to show); an empty root opens nothing. */
export async function openOptionsPanel({ anchor, label, build, onClose = () => {}, phoneSurface = 'shelf' }) {
  const host = anchor.closest('#composer') || anchor.parentElement;
  const surface = anchor.closest('[data-session]');
  const content = document.createElement('div');
  content.className = 'chat-options-panel';
  const kind = phoneSurface !== 'popover' && inMobileMount(anchor) ? 'sheet' : 'popover';
  let state = null;
  let popover = null;
  // Swaps the shown view. In the sheet a step is a quick swipe: the old view slides out one way
  // while the new one slides in from the other (forward from the right, back from the left), and
  // the sheet's height glides to the new view's.
  let sheetHeight = 0;
  // One height glide at a time. The observer below sees the content resize on every frame of a glide,
  // so a height read then is not the view's own: it is measured once the glide has ended.
  let glide = null;
  const glideHeight = (sheet, from, to, timing) => {
    const own = sheet.animate([{ height: from + 'px' }, { height: to + 'px' }], timing);
    glide = own;
    own.finished.catch(() => {}).then(() => { if (glide === own) { glide = null; settleHeight(sheet); } });
  };
  const settleHeight = (sheet) => {
    if (glide) return;
    const now = sheet.offsetHeight;
    const before = sheetHeight;
    sheetHeight = now;
    if (now && before && now !== before && !reducedMotion()) glideHeight(sheet, before, now, { duration: motion().openMs, easing: motion().easing });
  };
  const show = (view, direction = 0) => {
    const sheet = kind === 'sheet' ? content.closest('.chat-options-sheet') : null;
    const before = sheet?.offsetHeight || 0;
    glide?.cancel();
    glide = null;
    // A view still sliding out is not the shown one: Back during a step leaves from the newer view.
    content.querySelectorAll('.chat-options-leaving').forEach((node) => node.remove());
    const old = content.firstElementChild;
    if (!sheet || !before || !direction || !old || reducedMotion()) {
      content.replaceChildren(view);
      if (sheet) sheetHeight = sheet.offsetHeight;
      return;
    }
    // The old view leaves the flow where it stands, so the panel takes the new view's height.
    const box = { top: old.offsetTop, left: old.offsetLeft, width: old.offsetWidth };
    old.classList.add('chat-options-leaving');
    old.setAttribute('aria-hidden', 'true');
    old.inert = true;
    Object.assign(old.style, { position: 'absolute', top: box.top + 'px', left: box.left + 'px', width: box.width + 'px', margin: '0' });
    content.append(view);
    const scroller = sheet.querySelector('.chat-options-sheet-body');
    if (scroller) scroller.scrollTop = 0;
    const after = sheet.offsetHeight;
    sheetHeight = after;
    const timing = { duration: motion().openMs, easing: motion().easing };
    if (after !== before) glideHeight(sheet, before, after, timing);
    view.animate([{ transform: `translateX(${direction * 100}%)` }, { transform: 'none' }], timing);
    old.animate([{ transform: 'none', opacity: 1 }, { transform: `translateX(${-direction * 35}%)`, opacity: 0 }], timing)
      .finished.catch(() => {}).then(() => old.remove());
  };
  // A phone's back press closes one level at a time: a drilled-in list first, then the panel.
  // Each open level owns a history entry, claimed only where the app shell answers back presses.
  let rootBack = null;
  let levelBack = null;
  let inLevel = false;
  const claim = (handler) => (backAnswered() ? pushBackHandler(handler) : null);
  const context = {
    anchor,
    surface,
    // 'popover' or 'sheet': a row whose view would open its own popover drills in on the sheet.
    kind,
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
      levelBack ||= claim(() => { levelBack = null; void showRoot(-1); return true; });
      inLevel = true;
      // The sheet always shows Back: it has no outside press beside it to leave a view by.
      if (!withBack && kind !== 'sheet') {
        view.append(body);
        show(view, 1);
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
      show(view, 1);
    },
    back() {
      const release = levelBack;
      levelBack = null;
      release?.();
      return showRoot(-1);
    },
    close: () => popover?.close(),
    note(message) {
      (surface || anchor).dispatchEvent(new CustomEvent('chat:note', { bubbles: true, detail: { message } }));
    },
  };
  async function showRoot(direction = 0) {
    inLevel = false;
    const rows = (await build(context)).filter(Boolean);
    const view = document.createElement('div');
    view.className = 'chat-options-view';
    view.append(...rows);
    show(view, direction);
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
  let resized = null;
  const closed = () => {
    window.removeEventListener('keydown', stepBack, true);
    resized?.disconnect();
    release();
    const level = levelBack;
    const root = rootBack;
    levelBack = null;
    rootBack = null;
    level?.();
    root?.();
    onClose();
  };
  popover = kind === 'sheet'
    ? openSheet({ anchor, content, label, onClose: closed })
    : openPopover({ anchor, content, label, role: 'dialog', width: 288, onClose: closed });
  rootBack = claim(() => { rootBack = null; popover?.close(); return true; });
  // A view whose content arrives after it is shown (a section still loading, a topic opened in
  // place) grows or shrinks the sheet with the same glide instead of a jump.
  if (kind === 'sheet' && typeof ResizeObserver === 'function') {
    const sheet = popover.element;
    sheetHeight = sheet.offsetHeight;
    resized = new ResizeObserver(() => settleHeight(sheet));
    resized.observe(content);
  }
  return popover;
}
