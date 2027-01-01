// The person's own notifications: what their agents did (GET /notifications/agents, fifty at a time)
// and the app's own entries, together by time, with filters. The app's rows are drawn by the page.
import { api } from '../../shell/api.js';
import { openInChat } from '../../shell/open-chat.js';
import { createSelect } from '../../components/config-controls/config-controls.js';
import { button, el, when } from './conversation.js';
import { agentSettings, FROM_AGENTS, FROM_APP, kindName, kindOfNotice } from './kinds.js';

const EMPTY = 'Nothing new. What your agents did, security warnings about your account, storage warnings, automatic cleanups and changes to your devices appear here.';

/** `appRow(notice)` draws one of the app's entries; `markRead(path, body, button)` marks and reloads. */
export function createNews({ appRow, markRead }) {
  const filter = { from: 'all', type: '', agent: '' };
  let app = { notices: [], unread: 0 };
  let news = { entries: [], next: null, unread: 0 };
  let failed = '';
  let quiet = '';
  // Only the newest question counts: a slow older answer must not undo a changed filter.
  let turn = 0;

  const section = el('section', 'alerts-news');
  const head = el('div', 'alerts-head');
  const body = el('div', 'alerts-news-body');
  const from = el('div', 'alerts-from');
  from.setAttribute('role', 'group');
  from.setAttribute('aria-label', 'From');
  for (const [value, label] of [['all', 'All'], ['app', 'App'], ['agents', 'Agents']]) {
    const choice = button(label, 'btn btn-sm', () => {
      filter.from = value;
      if (value === 'app') agent.setValue(filter.agent = '');
      if (filter.type && !typesOf(value).includes(filter.type)) filter.type = '';
      change();
    });
    choice.dataset.from = value;
    from.append(choice);
  }
  const type = createSelect({ label: 'Type', options: [['', 'Every type']], onChange: (value) => { filter.type = value; change(); } });
  const agent = createSelect({ label: 'Agent', options: [['', 'Every agent']], onChange: (value) => {
    filter.agent = value;
    if (value && filter.from === 'app') filter.from = 'all';
    change();
  } });
  const filters = el('div', 'alerts-filters');
  filters.append(from, type.element, agent.element);
  section.append(head, filters, body);

  // Somebody asking for a person stands in the section above these, while they wait.
  function typesOf(source) {
    return [...(source === 'app' ? [] : FROM_AGENTS.filter((id) => id !== 'help')), ...(source === 'agents' ? [] : FROM_APP)];
  }

  function fill(select, options, value) {
    const drawn = [...select.input.options].map((option) => option.value + option.textContent).join('\n');
    if (drawn !== options.map((option) => option.join('')).join('\n')) {
      select.input.replaceChildren(...options.map(([id, name]) => new Option(name, id)));
    }
    select.setValue(value);
  }

  function agentRow(entry) {
    const row = el('li', 'alert-item');
    row.dataset.severity = entry.severity;
    row.dataset.read = String(entry.read_at !== null);
    const top = el('div', 'alert-top');
    const status = el('span', 'alert-meta');
    status.setAttribute('role', 'status');
    top.append(el('span', 'alert-message', entry.title || 'Chat'), button('Open chat', 'btn btn-sm', async (open) => {
      open.disabled = true;
      try {
        await openInChat(entry.session_id);
        if (entry.read_at === null) await markRead('/api/v3/notifications/agents/read', { id: entry.id });
      } catch (error) {
        status.textContent = error.message;
      }
      open.disabled = false;
    }));
    if (entry.read_at === null) {
      top.append(button('Mark read', 'btn btn-sm', (read) => markRead('/api/v3/notifications/agents/read', { id: entry.id }, read)));
    }
    const about = el('span', 'alert-meta', when(entry.created_at) + ' · ');
    const name = el('a', 'alerts-agent', entry.agent.name || 'Agent');
    name.href = agentSettings(entry.agent.id);
    name.title = 'Notifications from this agent';
    about.append(name, ' · ' + kindName(entry.type));
    row.append(top, el('span', 'alert-reason', entry.text), about, status);
    return row;
  }

  const ofAgent = (notice) => !filter.agent || (notice.agents || []).some((one) => one.id === filter.agent);
  const shownNotices = () => (filter.from === 'agents' ? [] : app.notices
    .filter((notice) => (!filter.type || kindOfNotice(notice.kind) === filter.type) && ofAgent(notice)));

  function draw() {
    const unread = (filter.from === 'agents' ? 0 : app.unread) + (filter.from === 'app' ? 0 : news.unread);
    head.replaceChildren(el('h2', '', 'Your notifications' + (unread ? ' (' + unread + ' unread)' : '')));
    // With a type or an agent chosen, "all" would mark more than what is on screen.
    if (unread && !filter.type && !filter.agent) {
      head.append(button('Mark all read', 'btn btn-sm', async (all) => {
        if (filter.from !== 'app' && news.unread) await markRead('/api/v3/notifications/agents/read', {}, all);
        if (filter.from !== 'agents' && app.unread) await markRead('/api/v3/notices/read', {}, all);
      }));
    }
    if (quiet) head.append(el('p', 'alerts-quiet', 'Quiet hours until ' + quiet + '. New notifications wait here.'));
    for (const choice of from.children) choice.setAttribute('aria-pressed', String(choice.dataset.from === filter.from));
    fill(type, [['', 'Every type'], ...typesOf(filter.from).map((id) => [id, kindName(id)])], filter.type);
    const rows = [
      ...shownNotices().map((notice) => [notice.created_at, () => appRow(notice)]),
      ...(filter.from === 'app' ? [] : news.entries.map((entry) => [entry.created_at, () => agentRow(entry)])),
    ].sort((one, other) => other[0] - one[0]);
    const list = el('ul', 'alerts-list');
    list.append(...rows.map(([, row]) => row()));
    const filtered = filter.from !== 'all' || filter.type || filter.agent;
    body.replaceChildren(rows.length ? list : el('p', 'alerts-empty', filtered ? 'Nothing matches these filters.' : EMPTY));
    if (failed) body.append(el('p', 'alerts-empty', failed));
    if (news.next && filter.from !== 'app') body.append(button('Show older', 'btn btn-sm alerts-older', (more) => { more.disabled = true; void older(); }));
  }

  function ask(before) {
    const query = new URLSearchParams();
    if (filter.agent) query.set('agent', filter.agent);
    if (filter.type) query.set('type', filter.type);
    if (before) query.set('before', before);
    const text = query.toString();
    return api('/notifications/agents' + (text ? '?' + text : ''));
  }

  /** Reads the newest entries of the agents again; older ones already on screen stay. */
  async function read(keep) {
    const mine = ++turn;
    try {
      const [page, choices] = await Promise.all([ask(), api('/notifications/choices').catch(() => ({}))]);
      if (mine !== turn) return;
      quiet = choices.quiet_now ? choices.quiet.to : '';
      const old = keep && page.next ? news.entries.filter((entry) => entry.id < page.next) : [];
      news = { ...page, entries: [...page.entries, ...old], next: old.length ? news.next : page.next };
      failed = '';
    } catch {
      if (mine === turn) failed = 'What your agents did could not be read. It is tried again in a minute.';
    }
  }

  async function older() {
    const mine = ++turn;
    try {
      const page = await ask(news.next);
      if (mine !== turn) return;
      news = { ...page, entries: [...news.entries, ...page.entries] };
    } catch (error) {
      if (mine !== turn) return;
      failed = error.message;
    }
    draw();
  }

  async function change() {
    draw();
    await read(false);
    draw();
  }

  return {
    section,
    /** Draws `notices` (the app's entries) with what the agents did since the last time. */
    async refresh(notices) {
      app = notices;
      await read(true);
      draw();
    },
    /** The agents to choose from, as `{id, name}`. */
    agents(list) {
      fill(agent, [['', 'Every agent'], ...list.map((one) => [one.id, one.name])], filter.agent);
    },
  };
}
