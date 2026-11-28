// Session shelf: slides in from the right when the header's session title is pressed and lists
// the agent's active sessions with the same two-line rows as the old session dropdown
// (ui/chat/controls/session-dropdown/row.js). Choosing a row, or New session, hands the
// session to `select` and closes the shelf.

import { api } from '../../shell/api.js';
import { bindSessionMenu } from '../../components/session-menu/session-menu.js';
import { icon } from '../../components/icon/icon.js';
import { createBlock, fillBlock, isLive, setFlagCatalog, tickTimes } from '../../../ui/chat/controls/session-dropdown/row.js';

// The agent avatar and its Main Chat and live-run treatments come from the session list styles.
const STYLES = ['session-list.css', 'menu.css'].map((name) => `/ui/chat/controls/session-dropdown/${name}`)
  .concat('/ui/chat/main-chat-avatar/main-chat-avatar.css');

let open = null;

/** Main Chat first, then pinned, then the most recently active. */
function order(a, b) {
  return (b.main_chat === true) - (a.main_chat === true)
    || (b.pinned === true) - (a.pinned === true)
    || (b.last_active_at || 0) - (a.last_active_at || 0);
}

function rowFor(item, current) {
  const row = document.createElement('button');
  row.type = 'button';
  row.className = 'chat-shelf-row';
  row.dataset.id = item.id;
  if (item.id === current) row.setAttribute('aria-current', 'true');
  // The agent avatar at the left, as the session dropdown and the Sessions page draw it.
  const avatar = document.createElement('span');
  avatar.className = 'session-row-agent-icon' + (item.main_chat === true ? ' session-row-agent-main' : item.pinned ? ' sess-title-agent-warning' : '') + (isLive(item) ? ' session-row-agent-running' : '');
  avatar.setAttribute('aria-hidden', 'true');
  avatar.innerHTML = '<i data-lucide="bot" style="width:18px;height:18px"></i>';
  row.append(avatar, fillBlock(createBlock(), item, item.main_chat ? 'Main Chat' : item.title || 'New Session'));
  return row;
}

/** Closes the open shelf, if any. */
export function closeShelf() {
  open?.();
}

/**
 * Opens the shelf for `agentId`, marking `current`. `select(item)` receives the chosen session
 * row; `trigger` is the header control, which gets focus back on close.
 */
export function openShelf({ agentId, current, select, trigger, actions, request = api }) {
  if (open) return;
  for (const href of STYLES) {
    if (!document.querySelector(`link[href="${href}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
  }
  const backdrop = document.createElement('div');
  backdrop.className = 'chat-shelf-backdrop';
  const shelf = document.createElement('aside');
  shelf.className = 'chat-shelf';
  shelf.setAttribute('role', 'dialog');
  shelf.setAttribute('aria-label', 'Sessions');

  const head = document.createElement('div');
  head.className = 'chat-shelf-head';
  const title = document.createElement('h2');
  title.textContent = 'Sessions';
  const fresh = document.createElement('button');
  fresh.type = 'button';
  fresh.className = 'chat-shelf-btn';
  fresh.title = 'New session';
  fresh.setAttribute('aria-label', 'New session');
  fresh.innerHTML = icon('plus', 18);
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'chat-shelf-btn';
  close.title = 'Close';
  close.setAttribute('aria-label', 'Close');
  close.innerHTML = icon('chevron', 18);
  head.append(title, fresh, close);

  const list = document.createElement('div');
  list.className = 'chat-shelf-list';
  const status = document.createElement('p');
  status.className = 'chat-shelf-status';
  status.textContent = 'Loading sessions…';
  list.append(status);
  shelf.append(head);
  // The open session's own actions (Share, Request help, Agent active) sit under the heading.
  const actionRow = document.createElement('div');
  actionRow.className = 'chat-shelf-actions';
  if (actions) { actionRow.append(actions); shelf.append(actionRow); }
  shelf.append(list);
  document.body.append(backdrop, shelf);
  // A forced layout gives the closed position a frame to slide from; requestAnimationFrame
  // is not used because a hidden tab never runs it.
  shelf.getBoundingClientRect();
  shelf.classList.add('is-open');
  trigger?.setAttribute('aria-expanded', 'true');

  const timer = setInterval(() => tickTimes(list), 1000);
  const onKey = (event) => { if (event.key === 'Escape') done(); };
  function done() {
    open = null;
    clearInterval(timer);
    document.removeEventListener('keydown', onKey);
    trigger?.setAttribute('aria-expanded', 'false');
    actions?.remove();
    backdrop.remove();
    shelf.remove();
    trigger?.focus();
  }
  open = done;
  document.addEventListener('keydown', onKey);
  backdrop.addEventListener('click', done);
  close.addEventListener('click', done);

  const choose = (item) => { done(); select(item); };
  list.addEventListener('click', (event) => {
    const row = event.target.closest('.chat-shelf-row');
    const item = row && sessions.find((entry) => entry.id === row.dataset.id);
    if (item) choose(item);
  });
  fresh.addEventListener('click', async () => {
    fresh.disabled = true;
    try {
      choose(await request('/sessions', 'POST', { agent_id: agentId, client_request_id: crypto.randomUUID(), reuse_draft: true }));
    } catch (error) {
      fresh.disabled = false;
      status.textContent = 'Could not start a session: ' + error.message;
      list.prepend(status);
    }
  });

  let sessions = [];
  // Right-click or long-press on a row: the session options, in a popover.
  const mutate = async (item, action, fields = {}) => {
    const lifecycle = action === 'archive' || action === 'unarchive';
    await request(`/sessions/${encodeURIComponent(item.id)}${lifecycle ? '/' + action : ''}`, lifecycle ? 'POST' : action === 'delete' ? 'DELETE' : 'PATCH',
      { client_request_id: crypto.randomUUID(), expected_revision: item.metadata_revision, ...fields });
    await load();
  };
  const rename = (item, row) => {
    const label = row.querySelector('.session-row-title-label');
    if (!label) return;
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
      if (commit && title && title !== item.title) void mutate(item, 'patch', { title }).catch((error) => { status.textContent = error.message; list.prepend(status); });
    };
    input.addEventListener('click', (event) => event.stopPropagation());
    input.addEventListener('keydown', (event) => {
      event.stopPropagation();
      if (event.key === 'Enter') { event.preventDefault(); finish(true); }
      if (event.key === 'Escape') { event.preventDefault(); finish(false); }
    });
    input.addEventListener('blur', () => finish(true));
  };
  bindSessionMenu(list, {
    rowSelector: '.chat-shelf-row',
    itemFor: (row) => sessions.find((entry) => entry.id === row.dataset.id),
    actionsFor: (item, row) => ({
      pin: () => mutate(item, 'patch', { pinned: !item.pinned }),
      rename: () => rename(item, row),
      refresh: () => load(),
      flag: (changes) => mutate(item, 'patch', changes),
      archive: () => mutate(item, 'archive'),
    }),
    onError: (error) => { status.textContent = error.message; list.prepend(status); },
  });
  function load() {
    return request('/sessions?status=active').then((listing) => {
    setFlagCatalog(listing.flags);
    sessions = (Array.isArray(listing) ? listing : listing.sessions || [])
      .filter((item) => item.agent_id === agentId).sort(order);
    if (!sessions.length) { list.replaceChildren(status); status.textContent = 'No sessions yet.'; return; }
    list.replaceChildren(...sessions.map((item) => rowFor(item, current)));
    list.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest' });
    }).catch((error) => { status.textContent = 'Sessions unavailable: ' + error.message; });
  }
  void load();
}
