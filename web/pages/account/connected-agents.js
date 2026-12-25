'use strict';
// Connected agents (Manage account; docs/outside-agents.md): the outside agents, such as Claude or
// ChatGPT, this person allowed to use an agent here, each with Cancel. A paused one says why. One the
// person stopped in a chat may be let go on here too. Names come from the outside app, so they are only
// ever set as text.
import { confirmDialog } from '../../components/confirm-dialog/confirm-dialog.js';
import { day, help, item, lately, rows, say, status } from './parts.js';

const WAYS = {
  a2a: (agent) => `Asks ${agent} (A2A)`,
  mcp_agent: (agent) => `Asks ${agent} (MCP)`,
  mcp_tools: (agent) => `Uses the tools of ${agent} (MCP)`,
};
const PAUSED = {
  app_off: 'Paused: the administrator switched outside agents off.',
  level_off: 'Paused: this way in is switched off for you. Ask the agent’s owner.',
  no_access: 'Paused: you cannot use this agent now.',
};
const NONE = 'None yet. Assistants such as Claude or ChatGPT that you connect to an agent here show up in this list.';
const OFF = 'The administrator switched outside agents off. None is connected.';
const CHANGED = 'It changed meanwhile. This is the list now.';

export async function mountConnectedAgents(host, request) {
  let disposed = false;
  let shown = { available: true, more: false, connections: [] };
  const line = status();

  /** Runs `action`; when what it was about is gone by now, the list is read again instead. */
  const unlessGone = async (action) => {
    try { return await action(); } catch (error) {
      if (error.status !== 404) throw error;
      await load(CHANGED);
      return null;
    }
  };

  async function cancel(one) {
    const text = 'It loses access now. Its running work and the automations it made stop. Chats stay.';
    if (!await confirmDialog({ title: `Cancel ${one.name}?`, text, approveLabel: 'Cancel connection', cancelLabel: 'Keep it', danger: true })) return;
    const answer = await unlessGone(() => request('/outside-connections/' + encodeURIComponent(one.id), 'DELETE'));
    if (!answer) return;
    shown.connections = shown.connections.filter((other) => other.id !== one.id);
    draw(`${one.name} is cancelled.` + (answer.stopping ? ' It can start nothing any more; its running work stops within a few minutes.' : ''));
  }

  async function letContinue(one) {
    const { session_id: chat, request_id: id } = one.held;
    const answer = await unlessGone(() => request(`/outside-agents/chats/${encodeURIComponent(chat)}/continue`, 'POST', { request_id: id }));
    if (!answer) return;
    // One stop holds every connection of the same app with that agent.
    for (const other of shown.connections) if (other.held?.request_id === id) other.held = null;
    draw(`${one.name} may continue.`);
  }

  function draw(note = '') {
    if (disposed) return;
    const { available, more, connections } = shown;
    const list = rows('Connected agents');
    for (const one of connections) {
      const what = WAYS[one.way](one.agent_name || 'an agent you cannot use now');
      const made = item(list, one.name, `${one.host}${one.checked ? '' : ' (not checked)'}`, [
        ...(one.held ? [['Let it continue', () => letContinue(one)]] : []),
        ['Cancel', () => cancel(one)],
      ], { warning: [one.held ? 'You stopped it. It can start nothing until you let it continue.' : '', PAUSED[one.paused] || ''].filter(Boolean).join(' ') });
      const from = made.row.querySelector('.ac-ability-desc').firstChild;
      const used = one.last_used_at ? 'last used ' + lately(one.last_used_at) : 'not used yet';
      from.after(document.createElement('br'), what, document.createElement('br'), `Connected ${day(one.created_at)} · ${used} · ends ${day(one.expires_at)}`);
      for (const button of made.buttons) button.setAttribute('aria-label', `${button.textContent}: ${one.name}, ${what}`);
    }
    host.replaceChildren(
      connections.length ? list : help(available ? NONE : OFF),
      ...(more ? [help('These are the newest. Cancel some to see the older ones.')] : []),
      line);
    say(line, note);
  }

  async function load(note = '') {
    shown = await request('/outside-connections');
    draw(note);
  }
  await load();
  return () => { disposed = true; };
}
