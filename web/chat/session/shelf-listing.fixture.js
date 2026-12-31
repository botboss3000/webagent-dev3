// For the page tests: answers `GET /sessions?groups=…` from a list of rows the way the server does
// (session_groups in crates/modules/chat/host/api/sessions.rs).
import { SECTION_KEYS, isArchived, isMainChat, sessionSection } from './sections.js';

const byTime = (a, b) => (b.last_active_at || 0) - (a.last_active_at || 0) || a.id.localeCompare(b.id);
const inList = (a, b) => (b.main_chat === true) - (a.main_chat === true) || (b.pinned === true) - (a.pinned === true) || byTime(a, b);

export function answerGroups(rows, url, extra = {}) {
  const query = new URLSearchParams(url.split('?')[1]);
  const asked = (query.get('groups') || '').split(',');
  const without = (query.get('without') || '').split(',');
  const offset = Number(query.get('offset') || 0);
  const limit = Number(query.get('limit') || 30);
  const wanted = rows.filter((row) => (query.get('agent') ? row.agent_id === query.get('agent') : !without.includes(row.agent_id)));
  const found = Object.fromEntries(['main', ...SECTION_KEYS, 'list'].map((key) => [key, []]));
  for (const row of wanted) {
    const key = isMainChat(row) && !isArchived(row) ? 'main' : sessionSection(row);
    found[key].push(row);
    if (key !== 'settled' && key !== 'archived') found.list.push(row);
  }
  const groups = {};
  for (const [key, all] of Object.entries(found)) {
    all.sort(key === 'main' || key === 'archived' ? byTime : inList);
    groups[key] = { count: all.length };
    if (asked.includes(key)) Object.assign(groups[key], { sessions: all.slice(offset, offset + limit).map((row) => ({ ...row })), next_offset: offset + limit < all.length ? offset + limit : null });
  }
  return { groups, flags: [], ...extra };
}
