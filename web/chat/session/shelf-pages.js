// The session shelf's pages: 40 sessions at a time in the server's order (Main Chat, pins, then
// the most recently active), the rest only when the list is scrolled to them. Each filter's first
// page is kept for this page load, so the shelf opens on the rows it showed last while a fresh
// page loads behind them; the chat fetches it ahead once the page is idle.

export const PAGE_SIZE = 40;

// Per request helper (the app's cookie one, or a widget's), per agent filter (null: every agent):
// the last first page and the fetch still in flight.
const firstPages = new WeakMap();

/** The layout whose session menu and swipe buttons the rows ask for. */
export const rowProfile = () => (matchMedia('(max-width: 800px)').matches ? 'mobile' : 'desktop');

/** One page of active sessions from `offset`, for `agent` (null lists every agent's). */
export function sessionPage(request, agent = null, offset = 0, profile = rowProfile()) {
  const query = new URLSearchParams({ status: 'active', limit: String(PAGE_SIZE), offset: String(offset), profile });
  if (agent) query.set('agent', agent);
  return request('/sessions?' + query).then((listing) => ({
    sessions: Array.isArray(listing) ? listing : listing.sessions || [],
    next: listing.next_offset ?? null,
    flags: listing.flags,
    controls: listing.row_controls || {},
  }));
}

function entryFor(request, agent) {
  if (!firstPages.has(request)) firstPages.set(request, new Map());
  const entries = firstPages.get(request);
  if (!entries.has(agent)) entries.set(agent, { page: null, pending: null });
  return entries.get(agent);
}

/** Fetches the first page for `agent` and keeps it; a fetch already in flight is shared. */
export function refreshFirstPage(request, agent = null) {
  const entry = entryFor(request, agent);
  entry.pending ??= sessionPage(request, agent)
    .then((page) => { entry.page = page; return page; })
    .finally(() => { entry.pending = null; });
  return entry.pending;
}

/** The first page last fetched for `agent`, or null before any. */
export function cachedFirstPage(request, agent = null) {
  return firstPages.get(request)?.get(agent)?.page || null;
}

/** Every active and archived session for `agent` (null lists every agent's), for section mode's complete sections and counts. */
export function sectionPages(request, agent = null, profile = rowProfile()) {
  const listing = (status) => {
    const query = new URLSearchParams({ status, profile });
    if (agent) query.set('agent', agent);
    return request('/sessions?' + query).then((body) => ({
      sessions: Array.isArray(body) ? body : body.sessions || [],
      flags: body.flags,
      controls: body.row_controls || {},
    }));
  };
  return Promise.all([listing('active'), listing('archived')]).then(([active, archived]) => ({
    sessions: active.sessions.concat(archived.sessions),
    flags: archived.flags || active.flags,
    controls: { ...archived.controls, ...active.controls },
  }));
}
