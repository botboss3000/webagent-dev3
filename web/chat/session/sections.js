// Session list section mode, shared by the session shelf, the header session bar and the Sessions
// page: six fixed status sections (needs input, open, working, waiting, settled, archived), the
// saved list/section mode and which sections are open, the mark buttons, and the sticky header
// offsets that keep every section header on screen.

import { isLiveRunStatus } from '../core/run-status.js';
import { icon } from '../../components/icon/icon.js';

export const SECTION_KEYS = ['needs_input', 'open', 'working', 'waiting', 'settled', 'archived'];
export const SECTION_LABELS = {
  needs_input: 'Needs input',
  open: 'Open',
  working: 'Working',
  waiting: 'Waiting',
  settled: 'Settled',
  archived: 'Archived',
};
export const TOP_SECTIONS = ['needs_input', 'open'];
export const BOTTOM_SECTIONS = ['working', 'waiting', 'settled', 'archived'];
export const DEFAULT_OPEN_SECTIONS = ['needs_input', 'open'];
/** Flags that put an idle session in Needs input; a live waiting_approval run does too. */
const NEEDS_INPUT_FLAGS = ['needs_input', 'error', 'failed', 'incomplete'];
const MODES = ['section', 'list'];
const MODE_KEY = 'v3:sessions-mode';
const OPEN_KEY = 'v3:sessions-open-sections';

/** Whether a row is archived, in either catalog. */
export function isArchived(item) {
  return item?.status === 'archived' || item?._origin === 'archived';
}

/** Whether a row is a Main Chat: always above the sections, never settled or archived. */
export function isMainChat(item) {
  return item?.main_chat === true;
}

/** Whether the person may settle or archive this row: not a Main Chat and not somebody else's chat. */
export function canMark(item) {
  return !!item && !isMainChat(item) && item.shared !== true;
}

/** The section a session row belongs to: archived first, then live runs, the settled mark, closing flags, else open. */
export function sessionSection(item) {
  if (isArchived(item)) return 'archived';
  const run = item?.run_status;
  if (run === 'waiting_approval') return 'needs_input';
  if (run === 'waiting_external') return 'waiting';
  if (isLiveRunStatus(run)) return 'working';
  if (item?.settled === true) return 'settled';
  if (NEEDS_INPUT_FLAGS.includes(item?.flag)) return 'needs_input';
  if (item?.flag === 'waiting') return 'waiting';
  return 'open';
}

/** The views a list offers, as `views` in chat-sessions.json says ({first, shown}): the ones shown, and the one it opens in. */
export function viewsOf(views) {
  const shown = MODES.includes(views?.shown) ? [views.shown] : MODES.slice();
  return { shown, first: shown.length === 1 ? shown[0] : views?.first === 'list' ? 'list' : 'section' };
}

/** The view to draw: the only one `views` shows, else the one the person chose last, else the one it opens in ('section' when nothing says). */
export function readMode(views) {
  const { shown, first } = viewsOf(views);
  if (shown.length === 1) return first;
  try {
    const saved = globalThis.localStorage?.getItem(MODE_KEY);
    return MODES.includes(saved) ? saved : first;
  } catch {
    return first;
  }
}

/** Draws the button that switches the view: the current one's icon, and what a press does. */
export function paintModeButton(button, mode) {
  const section = mode === 'section';
  button.innerHTML = icon(section ? 'sections' : 'list', 18);
  button.title = section ? 'Section view — switch to list view' : 'List view — switch to section view';
  button.setAttribute('aria-label', button.title);
  button.setAttribute('aria-pressed', String(section));
}

/** A section's heading in the shelf; `count` null while it isn't known. */
export function sectionHead(key, count, open) {
  const head = document.createElement('button');
  head.type = 'button';
  head.className = 'chat-shelf-section-head';
  head.dataset.section = key;
  head.dataset.place = 'section:' + key;
  head.setAttribute('aria-expanded', String(open));
  head.setAttribute('aria-label', SECTION_LABELS[key] + (count === null ? '' : ', ' + count + ' session' + (count === 1 ? '' : 's')));
  head.innerHTML = '<span class="chat-shelf-section-name">' + SECTION_LABELS[key] + '</span><span class="chat-shelf-section-count">' + (count ?? '…') + '</span>';
  return head;
}

/** Saves the list mode and tells the other session surfaces (the shelf, header bar and page). */
export function writeMode(mode) {
  const value = mode === 'list' ? 'list' : 'section';
  try {
    globalThis.localStorage?.setItem(MODE_KEY, value);
  } catch {
    /* private mode: the choice still applies until the page reloads */
  }
  if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function') {
    window.dispatchEvent(new CustomEvent('v3:sessions-mode-changed', { detail: { mode: value } }));
  }
}

/** The sections the person left open; Needs input and Open start open. */
export function readOpenSections() {
  try {
    const saved = JSON.parse(globalThis.localStorage?.getItem(OPEN_KEY) || 'null');
    if (Array.isArray(saved)) return SECTION_KEYS.filter((key) => saved.includes(key));
  } catch {
    /* fall through to the defaults */
  }
  return DEFAULT_OPEN_SECTIONS.slice();
}

/** Saves which sections are open, shared by the shelf and the page. */
export function writeOpenSections(keys) {
  try {
    globalThis.localStorage?.setItem(OPEN_KEY, JSON.stringify(SECTION_KEYS.filter((key) => keys.includes(key))));
  } catch {
    /* private mode: the choice still applies until the page reloads */
  }
}

/** Opens or closes one section and returns the new open list. */
export function toggleOpenSection(key) {
  const open = new Set(readOpenSections());
  if (open.has(key)) open.delete(key);
  else open.add(key);
  const keys = SECTION_KEYS.filter((name) => open.has(name));
  writeOpenSections(keys);
  return keys;
}

/** Splits rows into the Main Chats block and the six sections; archived rows ignore pin order. */
export function groupSessions(rows) {
  const mainChats = [];
  const sections = Object.fromEntries(SECTION_KEYS.map((key) => [key, []]));
  const archived = [];
  for (const item of rows) {
    if (isMainChat(item) && !isArchived(item)) mainChats.push(item);
    else if (isArchived(item)) archived.push(item);
    else sections[sessionSection(item)].push(item);
  }
  mainChats.sort(byRecent);
  archived.sort(byRecent);
  sections.archived = archived;
  return { mainChats, sections };
}

function byRecent(a, b) {
  return (b?.last_active_at || 0) - (a?.last_active_at || 0) || String(a?.id || '').localeCompare(String(b?.id || ''));
}

/** The label of a mark button for a row's current state. */
export function markLabel(kind, active) {
  if (kind === 'settle') return active ? 'Un-settle session' : 'Settle session';
  return active ? 'Un-archive session' : 'Archive session';
}

/** A square mark button: green check to settle, archive icon to archive; the active one carries a red slash. */
export function markButton(kind, item, onPress) {
  const active = kind === 'settle' ? item?.settled === true : isArchived(item);
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'sess-mark is-' + kind + (active ? ' is-active' : '');
  button.dataset.mark = kind;
  button.dataset.active = active ? 'true' : 'false';
  button.setAttribute('aria-pressed', String(active));
  const label = markLabel(kind, active);
  button.title = label;
  button.setAttribute('aria-label', label);
  button.innerHTML = icon(kind === 'settle' ? 'check' : 'archive', 14)
    + (kind === 'archive' ? '<span class="sess-mark-confirm" aria-hidden="true">Archive?</span>' : '');
  button.addEventListener('click', (event) => {
    event.stopPropagation();
    if (kind === 'archive' && !active) {
      if (!button.classList.contains('is-armed')) {
        button.classList.add('is-armed');
        button.title = 'Archive?';
        button.setAttribute('aria-label', 'Confirm archive session');
        clearTimeout(button._disarm);
        button._disarm = setTimeout(() => disarmMark(button), 3000);
        return;
      }
      clearTimeout(button._disarm);
    }
    button.disabled = true;
    Promise.resolve()
      .then(() => onPress(kind, active))
      .catch(() => {
        button.disabled = false;
        disarmMark(button);
      });
  });
  return button;
}

/** Disarms an armed archive mark. */
export function disarmMark(button) {
  if (!button) return;
  clearTimeout(button._disarm);
  button.classList.remove('is-armed');
  button.title = markLabel(button.dataset.mark, button.dataset.active === 'true');
  button.setAttribute('aria-label', button.title);
}

/** The two stacked mark buttons for a table cell, or empty for Main Chat and somebody else's chat. */
export function markButtonsHTML(item) {
  if (!canMark(item)) return '';
  const archived = isArchived(item);
  const button = (kind, active) => {
    const label = markLabel(kind, active);
    return '<button type="button" class="sess-mark is-' + kind + (active ? ' is-active' : '') + '" data-mark="' + kind
      + '" data-active="' + active + '" aria-pressed="' + active + '" aria-label="' + label + '" title="' + label + '">'
      + icon(kind === 'settle' ? 'check' : 'archive', 14)
      + (kind === 'archive' ? '<span class="sess-mark-confirm" aria-hidden="true">Archive?</span>' : '')
      + '</button>';
  };
  return '<div class="sess-marks is-column">' + button('settle', item.settled === true) + button('archive', archived) + '</div>';
}

/**
 * Sets the sticky offsets that keep every visible section header on screen: a header rests at the
 * top under the ones before it (below `topOffset` px, such as a table's header row) once its place
 * is scrolled past, and at the bottom above the ones after it until its place is reached.
 * `headers` are the header elements in display order. Returns one header's height.
 */
export function layoutStickySections(headers, { topOffset = 0 } = {}) {
  if (!headers.length) return 0;
  const height = Math.round(headers[0].getBoundingClientRect().height) || 32;
  headers.forEach((el, index) => {
    el.style.setProperty('--sec-top', topOffset + index * height + 'px');
    el.style.setProperty('--sec-bottom', (headers.length - 1 - index) * height + 'px');
  });
  return height;
}

/**
 * How far a header's own place lies below where it rests in the top stack: negative once it was
 * scrolled past. `flow` is a box that marks that place (default: the header itself, unstuck).
 */
function belowStack(scroller, el, flow) {
  const position = el.style.position;
  if (!flow) el.style.position = 'static';
  const place = (flow || el).getBoundingClientRect().top;
  el.style.position = position;
  return place - scroller.getBoundingClientRect().top - (parseFloat(el.style.getPropertyValue('--sec-top')) || 0);
}

/**
 * For a press on an open section's header while it rests at the bottom, its rows out of sight
 * below: scrolls to them and returns true. Otherwise false, and the press closes the section.
 */
export function goToSection(scroller, el, { flow = null } = {}) {
  const off = belowStack(scroller, el, flow);
  const shown = el.getBoundingClientRect().top - scroller.getBoundingClientRect().top - (parseFloat(el.style.getPropertyValue('--sec-top')) || 0);
  if (off <= shown + 1) return false;
  scroller.scrollTop += off;
  return true;
}

/**
 * After a section was opened or closed: scrolls so its rows show right below its header, or, once
 * closed, back to its place when that is now above the view.
 */
export function keepHeaderInView(scroller, el, { expanded, flow = null } = {}) {
  const off = belowStack(scroller, el, flow);
  if (expanded || off < 0) scroller.scrollTop += off;
}
