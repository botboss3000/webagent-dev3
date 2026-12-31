import { isBuiltIn } from './built-in-agents.js';

// Sidebar agent order and stars: pure rules shared by the shell and its tests.
// Saved per user at /api/v3/user/agent-sidebar as {order, starred, hide_unstarred}.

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
// archived agents come back, and the app's own agents can only be opened.
export function menuItems({ id, owned, archived, personal }) {
  if (isBuiltIn(id)) return [{ action: 'open', label: 'Open in chat panel' }];
  if (archived) {
    return owned
      ? [{ action: 'unarchive', label: 'Unarchive' }, { action: 'delete', label: 'Permanent delete' }]
      : [];
  }
  if (personal) return [{ action: 'restore', label: 'Unarchive' }];
  return owned
    ? [{ action: 'open', label: 'Open in chat panel' }, { action: 'rename', label: 'Rename' },
      { action: 'archive', label: 'Archive' }, { action: 'delete', label: 'Permanent delete' }]
    : [{ action: 'open', label: 'Open in chat panel' }, { action: 'leave-archive', label: 'Leave in archive' },
      { action: 'leave', label: 'Leave permanently' }];
}

// Star or unstar one agent, keeping the starred list in sidebar order.
export function toggleStar({ order, starred }, id) {
  const set = new Set(starred);
  if (set.has(id)) set.delete(id); else set.add(id);
  return order.filter((item) => set.has(item));
}
