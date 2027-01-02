// Session menu: the options a session row offers, in a Popover (components/popover). A live
// session lists the actions its agent's design names for this person's level, in that order
// (chat-sessions.json menu.order: pin, rename, flag, archive, refresh, widget, copy_session_id);
// without an order it lists them all. Settle or Un-settle comes with `flag`, in both list views. An
// archived one offers unarchive and delete. A chat somebody else shared also offers Leave chat. App
// administrators always get Session id, which copies `agent, session: session`. Archive, unarchive
// and delete need a second press.
//
//   bindSessionMenu(container, { rowSelector, itemFor, actionsFor, orderFor, onError })
//
// opens it on right-click, or a long press (touch and pen), on any row under `container`.
// `modeFor(item)` is the view of the list it opens on (`section` or `list`), the person's own by default.
// `rowAt(event)` may find the row by pointer position instead of `rowSelector`.
// `leadFor(row)` may add rows above the session's own (the chat header's window rows), each
// [key, title, icon, action, confirm text]; an item with no id then shows only those (no session
// open yet, or a section heading's Settle all and Archive all).

import { openPopover } from '../popover/popover.js';
import { loadStyle, popoverStyle } from '../popover/popover-style.js';
import { flagToggle } from '../../chat/controls/session-dropdown/row.js';
import { isAdministrator } from '../../chat/core/administrator.js';
import { canMark, readMode } from '../../chat/session/sections.js';

const CSS = new URL('./session-menu.css', import.meta.url).href;
// Requested with the module, so the menu's look is normally there before the first press.
loadStyle(CSS);
if (!document.querySelector('link[href*="components/skeleton/skeleton.css"]')) loadStyle(new URL('../skeleton/skeleton.css', import.meta.url).href);
const HOLD_MS = 500;
const SLOP_PX = 8;

const glyph = (name) => `<i data-lucide="${name}" style="width:16px;height:16px" aria-hidden="true"></i>`;

/** Every action of a live session's menu; the default when nothing names an order. */
export const MENU_ACTIONS = ['pin', 'rename', 'widget', 'refresh', 'flag', 'archive', 'copy_session_id'];
/** What only the chat's owner may do: never offered on a chat someone else shared. */
const OWNER_ONLY = new Set(['pin', 'rename', 'flag', 'archive']);

/** `order` without what this row can't do: a shared chat's owner actions, Archive on a protected one. */
export function rowActions(item, order) {
  const fixed = item.main_chat === true || item.can_delete === false;
  return order.filter((id) => !(item.shared === true && OWNER_ONLY.has(id)) && !(fixed && id === 'archive'));
}

function entries(item, actions, order, mode) {
  // A header with no session open yet shows only its window rows.
  if (!item.id) return [];
  const archived = item.status === 'archived' || item._origin === 'archived';
  const protectedSession = item.main_chat === true || item.can_delete === false;
  if (archived) {
    return [
      ['unarchive', 'Unarchive session', 'archive-restore', actions.unarchive, 'Unarchive?'],
      ...(protectedSession ? [] : [['delete', 'Delete session', 'trash-2', actions.delete, 'Delete permanently?']]),
    ];
  }
  // Section mode ignores dismissal, so the flag row is hidden there; Settle/Un-settle is in both.
  const sectionMode = mode === 'section';
  const flag = sectionMode ? null : flagToggle(item);
  const settle = canMark(item) && actions.settle && order.includes('flag')
    && ['settle', item.settled ? 'Un-settle session' : 'Settle session', item.settled ? 'circle-x' : 'circle-check', actions.settle];
  const all = {
    pin: ['pin', item.pinned ? 'Unpin session' : 'Pin session', item.pinned ? 'pin-off' : 'pin', actions.pin],
    rename: ['rename', 'Rename session', 'pencil', actions.rename],
    widget: ['widget', 'Open in widget', 'messages-square', actions.widget || (() => openInWidget(item))],
    refresh: ['refresh', 'Refresh session', 'refresh-cw', actions.refresh],
    flag: flag && ['flag', flag.title, flag.glyph, () => actions.flag(flag.changes)],
    archive: ['archive', 'Archive session', 'archive', actions.archive, 'Archive?'],
  };
  const rows = rowActions(item, order).map((id) => all[id]).filter(Boolean);
  if (settle) rows.unshift(settle);
  // A chat somebody else shared can always be left, whatever the design lists; leaving asks first.
  if (item.shared === true && actions.leave) rows.push(['leave', 'Leave chat', 'log-out', actions.leave]);
  return rows;
}

/** Shows the agent's website widget over the app, added with the same loader script a website
 * embeds, and opens this session in it. Another agent's widget replaces the current one. */
async function openInWidget(item) {
  let widget = window.WebAgentWidget;
  if (widget && document.querySelector('script[data-webagent-test]')?.dataset.agent !== item.agent_id) {
    widget.destroy();
    delete window.WebAgentWidget;
    document.querySelector('script[data-webagent-test]')?.remove();
    widget = null;
  }
  if (!widget) {
    const script = Object.assign(document.createElement('script'), { src: '/web/embed/loader.js' });
    Object.assign(script.dataset, { agent: item.agent_id || '', webagentTest: '' });
    await new Promise((resolve, reject) => {
      script.onload = resolve;
      script.onerror = () => reject(new Error('The widget loader did not load.'));
      document.body.append(script);
    });
    widget = window.WebAgentWidget;
  }
  await widget.open();
  // The widget has its own sign-in: as a guest it cannot open this account's session.
  try { await widget.selectSession(item.id); } catch (error) {
    throw new Error(`${error.message}. Sign in inside the widget (Sign in, or type /login), then choose Open in widget again.`);
  }
}

/** Applies one menu action to a session through `request`: patch fields, archive, unarchive or delete. */
export function mutateSession(request, item, action, fields = {}) {
  const lifecycle = action === 'archive' || action === 'unarchive';
  return request(`/sessions/${encodeURIComponent(item.id)}${lifecycle ? '/' + action : ''}`, lifecycle ? 'POST' : action === 'delete' ? 'DELETE' : 'PATCH',
    { client_request_id: crypto.randomUUID(), expected_revision: item.metadata_revision, ...fields });
}

/** Swaps `label` for a title field; Enter or leaving it saves a changed title through `save`, Escape cancels. */
export function renameInline(label, item, save) {
  const input = Object.assign(document.createElement('input'), { className: 'session-row-title-input', value: item.title || '' });
  input.setAttribute('aria-label', 'Rename session');
  const original = [...label.childNodes];
  label.replaceChildren(input);
  input.focus();
  input.select();
  let finished = false;
  const finish = (commit) => {
    if (finished) return;
    finished = true;
    label.replaceChildren(...original);
    const title = input.value.trim();
    if (commit && title && title !== item.title) save(title);
  };
  input.addEventListener('click', (event) => event.stopPropagation());
  input.addEventListener('keydown', (event) => {
    event.stopPropagation();
    if (event.key === 'Enter') { event.preventDefault(); finish(true); }
    if (event.key === 'Escape') { event.preventDefault(); finish(false); }
  });
  input.addEventListener('blur', () => finish(true));
}

/** Shimmering bars in place of `count` menu rows; sized inline because the menu's stylesheet is what is missing. */
function placeholder(count) {
  const box = document.createElement('div');
  box.className = 'session-menu-loading';
  box.setAttribute('role', 'status');
  box.setAttribute('aria-label', 'Loading session actions');
  // The shared shimmer is painted in the panel's own colour, so the bars get visible tints here.
  box.style.cssText = 'display:grid;gap:2px;width:200px;--bg-elev:color-mix(in oklab, var(--fg-1) 9%, transparent);--bg-elev-2:color-mix(in oklab, var(--fg-1) 20%, transparent)';
  for (let index = 0; index < count; index += 1) {
    const bar = document.createElement('div');
    bar.className = 'sk-shimmer';
    bar.style.cssText = 'height:16px;margin:12px;border-radius:6px';
    box.append(bar);
  }
  return box;
}

/** Opens the menu for `item` at `point` (a pointer position) or under `anchor`. */
export function openSessionMenu({ item, anchor = null, point = null, actions, order = null, mode = readMode(), lead = null, onError = () => {} }) {
  const list = document.createElement('div');
  list.className = 'popover-menu session-menu';
  list.setAttribute('role', 'menu');
  let popover = null;
  let closed = false;
  const run = async (fn) => {
    popover?.close();
    try { await fn(); } catch (error) { onError(error); }
  };
  const add = (key, title, icon, fn, confirm = '') => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'popover-item' + (confirm && ['archive', 'delete'].includes(key) ? ' is-danger' : '');
    button.setAttribute('role', 'menuitem');
    button.dataset.action = key;
    button.innerHTML = `${glyph(icon)}<span>${title}</span>`;
    if (!fn) {
      button.disabled = true;
      button.title = `${title}: not available here`;
    } else if (confirm) {
      let timer = 0;
      button.addEventListener('click', () => {
        if (!button.classList.contains('is-armed')) {
          button.classList.add('is-armed');
          button.querySelector('span').textContent = confirm;
          timer = setTimeout(() => { button.classList.remove('is-armed'); button.querySelector('span').textContent = title; }, 3000);
          return;
        }
        clearTimeout(timer);
        void run(fn);
      });
    } else {
      button.addEventListener('click', () => void run(fn));
    }
    list.append(button);
  };
  const separate = () => {
    const sep = document.createElement('div');
    sep.className = 'popover-sep';
    list.append(sep);
  };
  // Leading rows (a corner window's move, minimize and close) come first, set apart.
  if (lead?.length) {
    for (const [key, title, icon, fn, confirm] of lead) add(key, title, icon, fn, confirm);
    if (item.id) separate();
  }
  const listed = order || MENU_ACTIONS;
  const rows = entries(item, actions, listed, mode);
  for (const [key, title, icon, fn, confirm] of rows) add(key, title, icon, fn, confirm);
  const archived = item.status === 'archived' || item._origin === 'archived';
  if (item.id && (archived || listed.includes('copy_session_id') || isAdministrator())) {
    if (rows.length) separate();
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'popover-item session-menu-id';
    button.setAttribute('role', 'menuitem');
    button.dataset.action = 'copy_session_id';
    button.innerHTML = `${glyph('copy')}<span>Session id</span>`;
    button.addEventListener('click', () => {
      void navigator.clipboard?.writeText(`${item.agent_id || 'shared_default'}, session: ${item.id}`);
      button.querySelector('span').textContent = 'Copied ✓';
      setTimeout(() => popover?.close(), 600);
    });
    list.append(button);
  }
  // Nothing to offer here: no empty box.
  if (!list.childElementCount) return null;
  // Never show the rows without their stylesheets: a glimmer holds their place until both apply.
  const styles = [popoverStyle(), loadStyle(CSS)];
  const styled = styles.every((style) => style.ready);
  const content = [...list.childNodes];
  if (!styled) list.replaceChildren(placeholder(list.querySelectorAll('button').length));
  popover = openPopover({ anchor, point, content: list, label: 'Session actions', role: 'menu', placement: 'below', align: 'end', width: null, data: { source: 'session-menu' }, onClose: () => { closed = true; } });
  // The long press that opened the menu can end on it: no text selection or system menu there.
  popover.element.addEventListener('contextmenu', (event) => event.preventDefault());
  const show = () => {
    window.lucide?.createIcons?.();
    list.querySelector('button:not(:disabled)')?.focus({ preventScroll: true });
  };
  if (styled) show();
  else {
    Promise.all(styles.map((style) => style.done)).then(() => {
      if (closed) return;
      list.replaceChildren(...content);
      show();
      popover.place();
    }, (error) => {
      if (!closed) popover.close();
      onError(error);
    });
  }
  return popover;
}

/** Right-click or long-press on a row opens its menu; the press that opened it does not also click the row. */
export function bindSessionMenu(container, { rowSelector, rowAt = null, itemFor, actionsFor, orderFor = () => null, modeFor = () => readMode(), leadFor = () => null, onError, signal }) {
  // rowAt(event) finds the row by position instead, for a row that lets the pointer through.
  const rowOf = (event) => (rowAt ? rowAt(event) : event.target.closest(rowSelector));
  let timer = 0;
  let start = null;
  let opened = 0;
  const open = (row, point) => {
    const item = itemFor(row);
    if (!item) return false;
    const lead = leadFor(row);
    if (!item.id && !lead?.length) return false;
    opened = Date.now();
    openSessionMenu({ item, point, actions: actionsFor(item, row), order: orderFor(item), mode: modeFor(item), lead, onError });
    return true;
  };
  const cancel = () => { clearTimeout(timer); timer = 0; start = null; };
  container.addEventListener('contextmenu', (event) => {
    const row = rowOf(event);
    if (!row || !itemFor(row)) return;
    event.preventDefault();
    event.stopPropagation();
    // A touch long press already opened it; the system's own contextmenu follows it.
    if (Date.now() - opened > 700) open(row, { x: event.clientX, y: event.clientY });
  }, { signal });
  container.addEventListener('pointerdown', (event) => {
    if (event.pointerType === 'mouse' || event.button > 0) return;
    const row = rowOf(event);
    if (!row) return;
    start = { x: event.clientX, y: event.clientY };
    timer = setTimeout(() => { timer = 0; open(row, start); }, HOLD_MS);
  }, { signal, passive: true });
  container.addEventListener('pointermove', (event) => {
    if (start && Math.hypot(event.clientX - start.x, event.clientY - start.y) > SLOP_PX) cancel();
  }, { signal, passive: true });
  for (const type of ['pointerup', 'pointercancel', 'pointerleave']) container.addEventListener(type, cancel, { signal, passive: true });
  // The release after a long press must not open the session under the finger.
  container.addEventListener('click', (event) => {
    if (Date.now() - opened < 700 && rowOf(event)) { event.preventDefault(); event.stopPropagation(); }
  }, { signal, capture: true });
  // No selection or callout over the rows; a position-found row's container (the whole chat) keeps them.
  if (!rowAt) container.classList.add('session-menu-host');
}
