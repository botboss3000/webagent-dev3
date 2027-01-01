import { isBuiltIn } from './built-in-agents.js';

// Sidebar agent order and stars: pure rules shared by the shell and its tests.
// Saved per user at /api/v3/user/agent-sidebar as {order, starred, hide_unstarred} and, for the session
// shelf, the agents ticked and unticked there {shelf_shown, shelf_hidden}.

// Merge the caller's active agents with the saved order and stars. Agents the saved order does
// not know (new ones, or every agent before the first save) go to the bottom, starred.
export function arrange(agents, saved = {}) {
  const ids = agents.map((agent) => agent.id);
  const known = new Set(ids);
  const order = (saved.order || []).filter((id) => known.has(id));
  const seen = new Set(order);
  const starred = new Set((saved.starred || []).filter((id) => known.has(id)));
  for (const id of ids) {
    if (seen.has(id)) continue;
    order.push(id);
    seen.add(id);
    starred.add(id);
  }
  return { order, starred: order.filter((id) => starred.has(id)), hide_unstarred: Boolean(saved.hide_unstarred) };
}

// The ids to draw: every agent, or only starred ones while the filter hides unstarred agents.
export function visibleIds({ order, starred, hide_unstarred }) {
  if (!hide_unstarred) return [...order];
  const keep = new Set(starred);
  return order.filter((id) => keep.has(id));
}

// Move one agent up (-1) or down (+1) among the given visible ids, keeping hidden ones in place.
export function moveBy(order, visible, id, delta) {
  const at = visible.indexOf(id);
  const target = visible[at + delta];
  if (at < 0 || target === undefined) return [...order];
  return moveTo(order, id, target, delta > 0);
}

// Move one agent next to another (after it when `after`), as a drop does.
export function moveTo(order, id, target, after) {
  if (id === target || !order.includes(id) || !order.includes(target)) return [...order];
  const next = order.filter((item) => item !== id);
  next.splice(next.indexOf(target) + (after ? 1 : 0), 0, id);
  return next;
}

// The right-click / long-press menu entries for one agent: owners manage it, others leave it,
// archived agents come back, and the app's own agents can only be opened. Notifications is the page
// with what this person wants to hear from the agent (web/pages/notifications/choices.js).
const NOTIFICATIONS = { action: 'notifications', label: 'Notifications' };
export function menuItems({ id, owned, archived, personal }) {
  if (isBuiltIn(id)) return [{ action: 'open', label: 'Open in chat panel' }, NOTIFICATIONS];
  if (archived) {
    return owned
      ? [{ action: 'unarchive', label: 'Unarchive' }, { action: 'delete', label: 'Permanent delete' }]
      : [];
  }
  if (personal) return [{ action: 'restore', label: 'Unarchive' }];
  return owned
    ? [{ action: 'open', label: 'Open in chat panel' }, NOTIFICATIONS, { action: 'rename', label: 'Rename' },
      { action: 'archive', label: 'Archive' }, { action: 'delete', label: 'Permanent delete' }]
    : [{ action: 'open', label: 'Open in chat panel' }, NOTIFICATIONS, { action: 'leave-archive', label: 'Leave in archive' },
      { action: 'leave', label: 'Leave permanently' }];
}

// Star or unstar one agent, keeping the starred list in sidebar order.
export function toggleStar({ order, starred }, id) {
  const set = new Set(starred);
  if (set.has(id)) set.delete(id); else set.add(id);
  return order.filter((item) => set.has(item));
}

/** Whether the session shelf shows an agent's sessions: as ticked there, and until then when it is starred
 *  (an agent the saved order does not know counts as starred, as in arrange). */
export function isShown({ order = [], starred = [], shelf_shown = [], shelf_hidden = [] }, id) {
  return shelf_shown.includes(id) || ((starred.includes(id) || !order.includes(id)) && !shelf_hidden.includes(id));
}

/** The shelf's ticks with one agent ticked or unticked; the star stays as it is. Agents no longer listed are dropped. */
export function setShown(saved, id, on) {
  const others = (ids = []) => ids.filter((other) => other !== id && saved.order.includes(other));
  const [shown, hidden] = [others(saved.shelf_shown), others(saved.shelf_hidden)];
  (on ? shown : hidden).push(id);
  return { shelf_shown: shown, shelf_hidden: hidden };
}

/** `arrange` with the shelf's ticks. While the person has starred agents unticked there, they chose whose
 *  sessions show, so an agent the saved order does not know yet arrives unticked. */
export function admit(agents, saved = {}) {
  const view = arrange(agents, saved);
  const { order = [], mine = [], shelf_shown = [], shelf_hidden = [] } = saved;
  const known = view.order.filter((id) => order.includes(id) && !mine.includes(id));
  const stars = known.filter((id) => view.starred.includes(id));
  const choosing = known.length > 0 && !(stars.length && stars.every((id) => isShown(saved, id)));
  const fresh = choosing ? view.order.filter((id) => !order.includes(id) && !shelf_shown.includes(id) && !shelf_hidden.includes(id)) : [];
  return { ...view, shelf_shown, shelf_hidden: [...shelf_hidden, ...fresh] };
}
