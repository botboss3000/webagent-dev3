'use strict';
// Linked browsers (Manage account): the WebAgent browser extensions linked to this account, each
// revocable, and the sites shared agents asked to use in this person's browser. A member of someone
// else's agent agrees to each site once; the server and the extension both refuse a site without that
// agreement. Sites that wait for an answer come first.
import { brand } from '../../shared-assets/brand/brand.js';
import { day, heading, help, item, lately, rows, say, status } from '../shared/account-parts.js';

export async function mountLinkedBrowsers(host, request) {
  let disposed = false;
  const line = status();
  const act = (label, kind, path, method, note) => [label, async () => { await request(path, method); await load(note); }, kind];

  async function load(note = '') {
    const [{ devices = [] }, { consents = [] }, roster] = await Promise.all([
      request('/browser/devices'), request('/browser/consents'), request('/models/agents').catch(() => ({ agents: [] }))]);
    if (disposed) return;
    const names = new Map((roster.agents || []).map((agent) => [agent.id, agent.name || agent.display_name || agent.id]));
    const agent = (id) => names.get(id) || id;
    const site = (consent) => '/browser/consents/' + consent.id;
    const list = (things, draw) => { const made = rows(); for (const thing of things) draw(made, thing); return made; };
    const asked = consents.filter((c) => c.state === 'asked'), allowed = consents.filter((c) => c.state === 'allowed');
    const parts = [];
    if (asked.length) parts.push(heading('Waiting for your answer'), list(asked, (l, c) => item(l, c.host, agent(c.agent_id) + ' asks to use this site in your browser.', [
      act('Allow', 'primary', site(c), 'POST', c.host + ' is allowed.'), act('Decline', '', site(c), 'DELETE', c.host + ' is declined.')])));
    parts.push(heading('Browsers'), devices.length ? list(devices, (l, d) => item(l, d.name || 'Browser', `Linked ${day(d.created)} · ${d.online ? 'online now' : 'last used ' + lately(d.last_seen)}`, [
      act('Unlink', '', '/browser/devices/' + encodeURIComponent(d.id), 'DELETE', (d.name || 'The browser') + ' is unlinked.')], d.outdated ? { warning: 'Out of date: update the extension there.' } : {}))
      : help(`None yet. The ${brand.name} browser extension links itself while you are signed in here, and lets your agents work in that browser.`));
    if (allowed.length) parts.push(heading('Sites shared agents may use'), list(allowed, (l, c) => item(l, c.host, agent(c.agent_id) + ' · since ' + day(c.at), [
      act('Remove', '', site(c), 'DELETE', c.host + ' is removed.')])));
    if (!consents.length) parts.push(help('An agent someone else runs may use a site in your browser only after you allow it here.'));
    host.replaceChildren(...parts, line);
    say(line, note);
  }
  await load();
  return () => { disposed = true; };
}
