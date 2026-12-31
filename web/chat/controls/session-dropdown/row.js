// Two-line session row block shared by the chat session dropdown, its trigger and the
// Agents → Sessions title column. Flag labels and colour roles come from the session
// list's `flags` catalog (config/engine/gates/closing_status.json).
import {chipCounts} from '../../elements/activity-group/index.js';
import {isLiveRunStatus} from '../../core/run-status.js';

let catalog = new Map();
/** Adopt the flag catalog the session list returned. */
export function setFlagCatalog(flags) {
  if (Array.isArray(flags) && flags.length) catalog = new Map(flags.map(flag => [flag.key, flag]));
}
/** Whether the session's newest run is still live (LIVE_RUN_STATUSES in core/run-status.js). */
export const isLive = item => isLiveRunStatus(item?.run_status);
/** The words a live run's status shows in the progress bar and activity group (docs/live-activity.md). */
export const PHASE = { running: 'Working…', queued: 'Queued…', waiting_approval: 'Waiting for approval…', waiting_gate: 'Checking response…', waiting_external: 'Waiting for build…', recovery: 'Recovering…', ready: 'Starting…', resuming: 'Resuming…' };
/** The flag key a row's chip shows: a queued or approval-waiting run, else the undismissed settled flag (`ignoreDismissed`: section mode keeps the chip). */
export function rowFlag(item, ignoreDismissed = false) {
  if (item?.run_status === 'queued') return 'queued';
  if (item?.run_status === 'waiting_approval') return 'awaiting_approval';
  if (isLive(item)) return '';
  return item?.flag && (ignoreDismissed || !item.flag_dismissed) ? item.flag : '';
}
/** Whether a settled row's note is still being written (shows typing dots in its place). */
export const notePending = item => !isLive(item) && item?.notification_pending === true && !item?.notification;
// Load the typing-ellipsis stylesheet once, under the id the chat elements use.
function ellipsisStyle() {
  const id = 'chat-element-style-typing-ellipsis';
  if (document.getElementById(id)) return;
  const link = Object.assign(document.createElement('link'), {id, rel:'stylesheet', href:new URL('../../elements/typing-ellipsis/style.css', import.meta.url).href});
  document.head.append(link);
}
/** Formats an age in seconds as 45s, 12m, 3h, 2d, 5w, then a short date. */
export function elapsed(ts) {
  if (!ts) return '';
  const seconds = Math.max(0, Math.floor(Date.now() / 1000 - ts));
  for (const [unit, size, step] of [['s',60,1], ['m',3600,60], ['h',86400,3600], ['d',604800,86400], ['w',2419200,604800]]) {
    if (seconds < size) return Math.floor(seconds / step) + unit;
  }
  return new Date(ts * 1000).toLocaleDateString(undefined, {month:'short', day:'numeric'});
}
/** Formats a running run's duration as 12s, 1m 12s or 1h 4m. */
export function duration(ts) {
  if (!ts) return '';
  const seconds = Math.max(0, Math.floor(Date.now() / 1000 - ts));
  if (seconds < 60) return seconds + 's';
  if (seconds < 3600) return Math.floor(seconds / 60) + 'm ' + (seconds % 60) + 's';
  return Math.floor(seconds / 3600) + 'h ' + Math.floor(seconds % 3600 / 60) + 'm';
}
/** Refresh every ticking time label under `root`, writing only changed text. */
export function tickTimes(root) {
  for (const node of root.querySelectorAll('[data-ts]')) {
    const ts = Number(node.dataset.ts), value = node.dataset.clock === 'run' ? duration(ts) : elapsed(ts);
    if (node.textContent !== value) node.textContent = value;
  }
}
const make = (cls, text = '') => Object.assign(document.createElement('span'), {className:cls, textContent:text});

const RING_GAP = 3, RING_STROKE = 2;
function ringGeom(size) {
  const r = size / 2 + RING_GAP + RING_STROKE / 2;
  const box = 2 * (r + RING_STROKE / 2);
  const c = box / 2;
  const circ = 2 * Math.PI * r;
  return { r, box, c, circ };
}
/** SVG ring markup for a live session avatar, matching the Chat options context ring spinner. */
export function liveRingHTML(size = 18) {
  const { r, box, c, circ } = ringGeom(size);
  return `<svg class="session-live-ring" viewBox="0 0 ${box} ${box}" width="${box}" height="${box}" aria-hidden="true"><g class="session-live-ring-spin"><circle class="session-live-ring-circle" cx="${c}" cy="${c}" r="${r}" stroke-dasharray="${circ}" stroke-dashoffset="${circ * 0.75}" transform="rotate(-90 ${c} ${c})"/></g></svg>`;
}
/** Show or remove the live ring on an avatar element. */
export function setLiveRing(avatar, live, size = 18) {
  avatar.querySelector('.session-live-ring')?.remove();
  if (live) avatar.insertAdjacentHTML('beforeend', liveRingHTML(size));
}
/** Build an empty two-line block: title and flag on top, note and time below. */
export function createBlock() {
  const block = make('srow-block');
  const top = make('srow-top'), bottom = make('srow-bottom');
  const note = make('srow-note');
  const dots = make('chat-typing-ellipsis srow-note-dots');
  dots.hidden = true;
  dots.setAttribute('role', 'status');
  dots.setAttribute('aria-label', 'Writing note');
  for (let i = 0; i < 3; i++) dots.append(Object.assign(make(''), {ariaHidden:'true'}));
  note.append(make('srow-note-text'), dots);
  const outside = make('srow-outside');
  outside.hidden = true;
  outside.setAttribute('role', 'img');
  const shared = make('srow-shared', 'Shared');
  shared.hidden = true;
  top.append(make('session-row-title-label'), shared, outside, make('srow-flag'));
  bottom.append(note, make('srow-time'));
  block.append(top, bottom);
  return block;
}
/** Fill a block from one session row; `title` overrides the label text, `ignoreDismissed` shows a dismissed flag's chip. */
export function fillBlock(block, item, title = item?.title || 'New Session', { ignoreDismissed = false } = {}) {
  const label = block.querySelector('.session-row-title-label');
  // An open inline rename field owns the label until it closes; a refresh must not delete it.
  if (label && !label.querySelector('input') && label.textContent !== title) label.textContent = title;
  // A chat an outside agent started names it. The agent chose that name, so it is plain text.
  const outside = block.querySelector('.srow-outside'), name = item?.outside_agent?.name || '';
  outside.hidden = !name;
  outside.textContent = name;
  outside.title = name ? name + ' · Agent connection. The name is not verified.' : '';
  outside.setAttribute('aria-label', outside.title);
  // A chat with others in it: one's own, or somebody else's. The owner's name is plain text.
  const shared = block.querySelector('.srow-shared');
  shared.hidden = item?.shared !== true && item?.shared_with !== true;
  shared.title = shared.hidden ? '' : item.shared === true ? `Shared by ${item.owner_name || 'somebody else'}` : 'Shared with others';
  const key = rowFlag(item, ignoreDismissed), spec = catalog.get(key);
  const flag = block.querySelector('.srow-flag');
  flag.hidden = !key;
  flag.textContent = spec?.label || key.replace(/_/g, ' ');
  flag.dataset.tone = spec?.tone || 'neutral';
  flag.title = spec?.tooltip || flag.textContent;
  const live = isLive(item);
  const text = live ? chipCounts(item?.activity_counts || {}) : item?.notification || '';
  const note = block.querySelector('.srow-note-text');
  if (note.textContent !== text) note.textContent = text;
  note.parentElement.title = text;
  const pending = notePending(item), dots = block.querySelector('.srow-note-dots');
  if (pending) ellipsisStyle();
  if (dots) dots.hidden = !pending;
  const time = block.querySelector('.srow-time');
  const ts = live ? item?.run_started_at : item?.flag_set_at || item?.last_active_at;
  time.dataset.clock = live ? 'run' : 'since';
  if (ts) time.dataset.ts = ts; else delete time.dataset.ts;
  time.textContent = !ts ? '' : live ? duration(ts) : elapsed(ts);
  time.title = live ? 'Run time' : ts ? (item?.flag_set_at ? 'Flag set ' : 'Last active ') + new Date(ts * 1000).toLocaleString() : '';
  block.classList.toggle('srow-live', live);
  return block;
}
/** One block's HTML, for renderers that build rows as strings. */
export const blockHTML = (item, title, options) => fillBlock(createBlock(), item, title, options).outerHTML;
/** The Mark Dismissed / Mark Active session update for a row with a settled flag, or null. */
export function flagToggle(item) {
  if (!item?.flag || !item.flag_run_id || isLive(item)) return null;
  const dismissed = !!item.flag_dismissed;
  return {title:dismissed ? 'Mark Active' : 'Mark Dismissed', glyph:dismissed ? 'bell-ring' : 'bell-off',
    changes:{flag_dismissed:!dismissed, flag_run_id:item.flag_run_id}};
}
/** Slide an overflowing note to its end and back once (desktop hover). */
function reveal(note) {
  const text = note.querySelector('.srow-note-text');
  const shift = note.clientWidth - text.scrollWidth;
  if (shift >= 0 || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  text.style.setProperty('--srow-shift', shift + 'px');
  text.classList.remove('srow-reveal'); void text.offsetWidth; text.classList.add('srow-reveal');
  text.addEventListener('animationend', () => text.classList.remove('srow-reveal'), {once:true});
}
/** Hover reveal and sideways drag scrolling for every note under `root`. A sideways drag
 *  never opens the row or its long-press menu; a vertical drag stays a list scroll. */
export function bindNotes(root, signal) {
  let drag = null;
  root.addEventListener('pointerover', event => {
    const note = event.target.closest?.('.srow-note');
    if (note && event.pointerType === 'mouse' && !note.contains(event.relatedTarget)) reveal(note);
  }, {signal});
  root.addEventListener('pointerdown', event => {
    const note = event.target.closest?.('.srow-note'); if (!note) return;
    const text = note.querySelector('.srow-note-text');
    drag = {note, text, id:event.pointerId, x:event.clientX, y:event.clientY, max:Math.min(0, note.clientWidth - text.scrollWidth), active:false};
  }, {signal});
  root.addEventListener('pointermove', event => {
    if (!drag || event.pointerId !== drag.id) return;
    const dx = event.clientX - drag.x, dy = event.clientY - drag.y;
    if (!drag.active) {
      if (Math.abs(dy) > 8 && Math.abs(dy) >= Math.abs(dx)) { drag = null; return; }
      if (Math.abs(dx) < 8 || drag.max === 0) return;
      drag.active = true; drag.text.classList.remove('srow-reveal'); drag.text.classList.add('srow-dragging');
    }
    drag.text.style.transform = `translateX(${Math.max(drag.max, Math.min(0, dx))}px)`;
  }, {signal});
  const end = event => {
    if (!drag || event.pointerId !== drag.id) return;
    const {text, active} = drag; drag = null;
    if (!active) return;
    text.classList.remove('srow-dragging'); text.style.transform = '';
    // The release after a drag is not a row click; a later click is left alone.
    const until = Date.now() + 400;
    root.addEventListener('click', stop => { if (Date.now() < until) { stop.preventDefault(); stop.stopImmediatePropagation(); } }, {capture:true, once:true, signal});
  };
  root.addEventListener('pointerup', end, {signal});
  root.addEventListener('pointercancel', end, {signal});
}
