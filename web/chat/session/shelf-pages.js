// What the session shelf reads: every group's count, and one page of rows for the groups it draws
// (GET /sessions?groups=…). The groups are Main Chats, the six sections, and `list`, every active
// session that isn't settled. The last answer for each agent choice is kept for this page load, so
// the shelf opens on the rows it showed last while a fresh answer loads behind them.

/** Rows in one page of a group. */
export const PAGE_SIZE = 30;
/** The most rows one request may ask for per group. */
export const MOST_ROWS = 500;
export const ALL_GROUPS = ['main', 'needs_input', 'open', 'working', 'waiting', 'settled', 'archived', 'list'];
/** How many agent choices keep their last answer. */
const KEPT = 8;

// Per request helper (the app's cookie one, or a widget's): agent choice -> { groups, flags, controls }.
const keptPages = new WeakMap();

/** The layout whose session menu and swipe buttons the app's rows ask for; a website's chat names its own. */
export const rowProfile = () => (matchMedia('(max-width: 800px)').matches ? 'mobile' : 'desktop');

/**
 * Reads `groups` for `scope`: `agent` alone, or every agent but those in `without`. Resolves to
 * `groups` ({ key: { count, rows, next } }, rows null for a group only counted), `flags` and `controls`.
 */
export function readGroups(request, scope, groups, { offset = 0, limit = PAGE_SIZE, profile = rowProfile() } = {}) {
  const query = new URLSearchParams({ groups: groups.join(','), limit: String(limit), offset: String(offset), profile });
  if (scope.agent) query.set('agent', scope.agent);
  else if (scope.without?.length) query.set('without', scope.without.join(','));
  return request('/sessions?' + query).then((body) => ({
    groups: Object.fromEntries(Object.entries(body.groups || {}).map(([key, group]) => [key, {
      count: group.count || 0, rows: group.sessions || null, next: group.next_offset ?? null,
    }])),
    flags: body.flags,
    controls: body.row_controls || {},
  }));
}

/**
 * What is known of `scope` from the groups of another choice, until its own are read: their rows of its
 * agents, {} when there are none. Such a group is `partial`: its count may be off and it has no next page.
 */
export function narrowGroups(groups, scope) {
  const listed = (item) => (scope.agent ? item.agent_id === scope.agent : !(scope.without || []).includes(item.agent_id));
  const known = Object.entries(groups).filter(([, group]) => group.rows).map(([key, group]) => {
    const rows = group.rows.filter(listed);
    return [key, { count: group.next === null ? rows.length : group.count - (group.rows.length - rows.length), rows, next: group.next, partial: true }];
  });
  return known.some(([, group]) => group.rows.length) ? Object.fromEntries(known) : {};
}

const keyOf = (scope) => JSON.stringify([scope.agent || null, scope.agent ? [] : [...(scope.without || [])].sort()]);

/** The groups last shown for `scope`, or null before any. */
export function keptGroups(request, scope) {
  return keptPages.get(request)?.get(keyOf(scope)) || null;
}

/** Keeps what the shelf shows for `scope`. */
export function keepGroups(request, scope, page) {
  if (!keptPages.has(request)) keptPages.set(request, new Map());
  const pages = keptPages.get(request);
  const key = keyOf(scope);
  pages.delete(key);
  pages.set(key, page);
  if (pages.size > KEPT) pages.delete(pages.keys().next().value);
}
