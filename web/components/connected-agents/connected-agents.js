'use strict';
// Connected agents (docs/outside-agents.md, docs/outside-agents/tokens.md): the outside agents, such as
// Claude or ChatGPT, that may use an agent here, each with Cancel. A paused one says why. One the person
// stopped in a chat may be let go on here too. "Create a token" makes one for an app that has no sign-in of
// its own. Manage account shows a person's own with every agent; an agent's page those with that agent, and
// to a person who manages it everybody's. Names come from the outside app or its person, so they are only
// ever set as text.
import { confirmDialog } from '../confirm-dialog/confirm-dialog.js';
import { createNumberRow, createSelectRow, createTextRow } from '../config-rows/config-rows.js';
import { copyText } from '../models/clipboard.js';
import { actions, button, confirmStep, day, heading, help, item, node, rows, say, status } from '../../pages/shared/account-parts.js';

const HOUR = 3600, DAY = 86400;
const WAYS = {
  a2a: (agent) => `Asks ${agent} (A2A)`,
  mcp_agent: (agent) => `Asks ${agent} (MCP)`,
  mcp_tools: (agent) => `Uses ${agent}’s tools (MCP)`,
};
const WAY_NAMES = { mcp_tools: 'Uses its tools (MCP)', mcp_agent: 'Asks the agent (MCP)', a2a: 'Asks the agent (A2A)' };
// Outside agents switched off for the whole app pauses every connection (draw).
const OFF = 'switched off for the whole app.';
const PAUSED = {
  level_off: 'Paused: switched off for you.',
  no_access: 'Paused: you can’t use this agent now.',
};
// The same for somebody else's connection.
const PAUSED_THERE = { level_off: 'Paused: switched off for their level.', no_access: 'Paused: they can’t use this agent now.' };
const NONE = 'None yet.';
const CHANGED = 'It changed meanwhile.';
const LIVES = [[HOUR, '1 hour'], [DAY, '24 hours'], [7 * DAY, '1 week'], [30 * DAY, '1 month (30 days)'], ['custom', 'Custom'], ['forever', 'Forever']];
const UNUSED = [['', 'Never'], [7 * DAY, 'After 7 days'], [30 * DAY, 'After 30 days'], [90 * DAY, 'After 90 days']];
const options = (list) => list.map(([value, label]) => [String(value), label]);

/** "just now", "5 minutes ago", "3 days ago". */
export function ago(seconds, now = Date.now() / 1000) {
  const past = now - seconds;
  if (past < 600) return 'just now';
  const [size, word] = past < HOUR ? [60, 'minute'] : past < DAY ? [HOUR, 'hour'] : [DAY, 'day'];
  const count = Math.floor(past / size);
  return `${count} ${word}${count === 1 ? '' : 's'} ago`;
}

/** `agent` is the id of the one agent to show; without it, the person's own connections with every agent.
 *  `quiet` shows nothing while there is no connection and none can be made. Returns a function that ends it. */
export async function mountConnectedAgents(host, request, { agent = '', quiet = false } = {}) {
  let disposed = false;
  let shown = { available: true, more: false, connections: [] };
  const line = status();
  const box = node('div', '', 'connected-agents');
  host.append(box);
  const path = agent ? `/outside-agents/agents/${encodeURIComponent(agent)}/connections` : '/outside-connections';

  /** Runs `action`; when what it was about is gone by now, the list is read again instead. */
  const unlessGone = async (action) => {
    try { return await action(); } catch (error) {
      if (error.status !== 404) throw error;
      await load(CHANGED);
      return null;
    }
  };

  async function cancel(one) {
    const text = (one.person ? 'It is somebody else’s. ' : '') + 'It loses access now, and its running work and automations stop. Chats stay.';
    if (!await confirmDialog({ title: `Cancel ${one.name}?`, text, approveLabel: 'Cancel connection', cancelLabel: 'Keep it', danger: true })) return;
    const answer = await unlessGone(() => request(path + '/' + encodeURIComponent(one.id), 'DELETE'));
    if (!answer) return;
    shown.connections = shown.connections.filter((other) => other.id !== one.id);
    draw(`${one.name} is cancelled.` + (answer.stopping ? ' Its running work stops within a few minutes.' : ''));
  }

  async function letContinue(one) {
    const { session_id: chat, request_id: id } = one.held;
    const answer = await unlessGone(() => request(`/outside-agents/chats/${encodeURIComponent(chat)}/continue`, 'POST', { request_id: id }));
    if (!answer) return;
    // One stop holds every connection of the same app with that agent.
    for (const other of shown.connections) if (other.held?.request_id === id) other.held = null;
    draw(`${one.name} may continue.`);
  }

  async function replace(one) {
    const text = 'The old token stops working now, and its running work and automations stop. Chats stay.';
    if (!await confirmDialog({ title: `Replace the token of ${one.name}?`, text, approveLabel: 'Replace token', cancelLabel: 'Keep it' })) return;
    await given(() => unlessGone(() => request(`/outside-tokens/${encodeURIComponent(one.id)}/replace`, 'POST', {})));
  }

  /** Runs `make`, which gives a token; an administrator may have to confirm first that it is them. */
  async function given(make) {
    let made;
    try { made = await make(); } catch (error) {
      if (!error.data?.reauth) throw error;
      const factors = await request('/auth/second-factors');
      if (disposed) return;
      box.replaceChildren(confirmStep({ request, factors, text: 'Confirm it is you first.', label: 'Get the token',
        next: async () => { const late = await make(); if (late) handOver(late); }, cancel: () => load() }));
      return;
    }
    if (made) handOver(made);
  }

  /** The token, shown this one time. */
  function handOver(made) {
    if (disposed) return;
    const field = (label, value) => {
      const text = node('code', value, 'ac-input ac-input-text'), said = status();
      const copy = button('Copy', '', async () => {
        try { await copyText(value); say(said, 'Copied.'); } catch {
          window.getSelection()?.selectAllChildren(text);
          say(said, 'Selected: copy it by hand.');
        }
      });
      copy.setAttribute('aria-label', 'Copy: ' + label);
      const row = node('div', '', 'connected-agents-field');
      row.append(node('span', label, 'connected-agents-label'), text, copy, said);
      return row;
    };
    const title = heading(`Token for ${made.name}`);
    title.tabIndex = -1;
    box.replaceChildren(title,
      help('Copy the token now. It is not shown again.'),
      field('Address', made.address), field('Token', made.token),
      help('Anyone with it can use this agent as you. ' + (made.expires_at ? `It works until ${exact(made.expires_at)}.` : 'It has no end date.')),
      actions(button('Done', 'primary', () => load())));
    title.focus();
  }

  /** The form for a new token. */
  async function create() {
    const agents = agent ? [{ short_name: shown.short_name, name: '' }]
      : (await request('/models/agents')).agents.filter((one) => one.short_name && one.status === 'active');
    if (disposed) return;
    const form = node('div', '', 'connected-agents-form'), said = status();
    if (!agents.length) {
      box.replaceChildren(help('No agent is open to you.'), actions(button('Back', '', () => draw())));
      return;
    }
    const list = rows('New token');
    let chosen = agents[0].short_name, asked = 0;
    const how = node('div');
    let way = null;
    const waysOf = async () => {
      const mine = ++asked;
      way = null;
      how.replaceChildren();
      const { ways } = agent ? shown : await request('/outside-tokens/ways/' + encodeURIComponent(chosen));
      if (mine !== asked) return;
      if (!ways.length) { how.append(help('This agent is not open to you.')); return; }
      way = createSelectRow(inside(how), { title: 'What it does', options: ways.map((id) => [id, WAY_NAMES[id]]), value: ways[0], hover: false });
    };
    const name = createTextRow(list, { title: 'App name', maxLength: 60, hover: false });
    if (!agent) {
      createSelectRow(list, { title: 'Agent', hint: agents.length > 7 ? 'Others: on the agent’s own page.' : '', hover: false,
        options: agents.map((one) => [one.short_name, one.name]), value: chosen,
        onSave: async (next) => { chosen = next; await waysOf(); } });
    }
    list.append(how);
    const custom = node('div');
    const life = createSelectRow(list, { title: 'Works for', hover: false, options: options(LIVES), value: String(7 * DAY),
      onSave: async (next) => { custom.hidden = next !== 'custom'; warn.hidden = next !== 'forever'; } });
    const inner = inside(custom);
    const days = createNumberRow(inner, { title: 'Days', value: 2, min: 0, max: 3650, hover: false });
    const hours = createNumberRow(inner, { title: 'Hours', value: 0, min: 0, max: 23, hover: false });
    custom.hidden = true;
    const warn = help('It works until you cancel it or change your password.');
    warn.hidden = true;
    list.append(custom, warn);
    const unused = createSelectRow(list, { title: 'Cancel if unused', hover: false, options: options(UNUSED), value: String(30 * DAY) });
    const seconds = () => {
      const value = life.getValue();
      if (value === 'forever') return null;
      return value === 'custom' ? days.getValue() * DAY + hours.getValue() * HOUR : Number(value);
    };
    const go = button('Create token', 'primary', async () => {
      say(said);
      if (!name.getValue().trim()) { say(said, 'Give it a name first.', true); name.control.focus(); return; }
      if (!way) { say(said, 'This agent is not open to you.', true); return; }
      const body = { agent: chosen, way: way.getValue(), name: name.getValue().trim(), seconds: seconds(), unused_after: Number(unused.getValue()) || null };
      go.disabled = true;
      try { await given(() => request('/outside-tokens', 'POST', body)); } catch (error) { say(said, error.message, true); } finally { go.disabled = false; }
    });
    form.append(help('For apps that ask for a token. Claude, ChatGPT and Gemini don’t.'), list, actions(button('Back', '', () => draw()), go), said);
    box.replaceChildren(form);
    name.control.focus();
    await waysOf();
  }

  function draw(note = '') {
    if (disposed) return;
    const { available, more, connections } = shown;
    const may = available && (!agent || shown.ways?.length > 0);
    box.hidden = quiet && !may && !connections.length;
    const list = rows(agent ? 'Agent connections' : 'Account connections');
    for (const one of connections) {
      // On an agent's own page the agent goes without saying.
      const what = agent ? WAY_NAMES[one.way] : WAYS[one.way](one.agent_name || 'an agent you can’t use now');
      const where = one.token ? 'By token' : `${one.host}${one.checked ? '' : ' (not checked)'}`;
      const made = item(list, one.name, where, [
        ...(one.held ? [['Let it continue', () => letContinue(one)]] : []),
        ...(one.token && !one.person ? [['Replace', () => replace(one)]] : []),
        ['Cancel', () => cancel(one)],
      ], { warning: [one.held ? 'You stopped it.' : '',
        one.paused === 'app_off' ? 'Paused: ' + OFF : (one.person ? PAUSED_THERE : PAUSED)[one.paused] || ''].filter(Boolean).join(' ') });
      const from = made.row.querySelector('.list-hint').firstChild;
      const used = one.last_used_at ? 'Used ' + ago(one.last_used_at) : 'Not used yet';
      const whose = one.person ? (one.person.visitor ? 'a visitor' : one.person.username) : shown.manage ? 'you' : '';
      // Two lines under the host: what it does and whose, then when it was used and when it ends.
      const ends = [one.expires_at ? day(one.expires_at) : '', one.unused_ends_at ? day(one.unused_ends_at) + ' if unused' : ''].filter(Boolean).join(', or ');
      from.after(document.createElement('br'), [what, whose].filter(Boolean).join(' · '),
        document.createElement('br'), `${used} · ${ends ? 'ends ' + ends : 'no end date'}`);
      for (const press of made.buttons) press.setAttribute('aria-label', `${press.textContent}: ${one.name}, ${what}`);
    }
    box.replaceChildren(
      connections.length ? list : help(available ? NONE : 'S' + OFF.slice(1)),
      ...(more ? [help('Only the newest. Cancel some to see older ones.')] : []),
      ...(may ? [actions(button('Create a token', '', async (event) => {
        const press = event.currentTarget;
        press.disabled = true;
        try { await create(); } catch (error) { say(line, error.message, true); } finally { press.disabled = false; }
      }))] : []),
      line);
    say(line, note);
  }

  async function load(note = '') {
    shown = await request(path);
    draw(note);
  }
  await load();
  return () => { disposed = true; box.remove(); };
}

const inside = (host) => { const list = rows(); host.append(list); return list; };
const exact = (seconds) => new Date(seconds * 1000).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
