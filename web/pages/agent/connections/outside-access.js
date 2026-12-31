// The Connections card on Connections and sharing (docs/outside-agents/access.md, 8.2): the switches
// that let assistants such as Claude use this agent for the people of one capability level, the links
// (the same at every level) and who is connected now. The switches join the page's draft; the server
// sends the addresses.
import {createConfigList, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {mountConnectedAgents} from '../../../components/connected-agents/connected-agents.js';
import {_markDrafted} from '../../../components/models/dom-utils.js';
import {WAYS, addressList} from '../abilities/connect-assistant.js';

const node = (tag, className = '', text = '') => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
};

/** Whether the Tool guard holds critical tools at a level, and why not: 'on', 'agent' (the agent's
 *  own setting), 'level', or the name of the level above that switched it off. The server counts a
 *  guard as off when a level of the ladder down to this one switches it off and none says on. */
export function toolGuard(data, levelId) {
  if (['off', 'record'].includes(data.settings?.task_progress?.critical_guard)) return 'agent';
  const {order = [], levels = {}} = data.capability_levels || {};
  const chain = order.slice(0, order.indexOf(levelId) + 1);
  const own = id => levels[id]?.runtime?.critical_guard;
  if (chain.some(id => own(id) === true) || !chain.some(id => own(id) === false)) return 'on';
  return own(levelId) === false ? 'level' : levels[chain.find(id => own(id) === false)].name;
}

/** The warning while the Tool guard is off here, with a link to where it is changed (Abilities). */
export function guardNote(guard, agentId) {
  const note = node('p', 'oa-note is-warning', 'Critical tools run without asking '
    + ({level: 'at this level', agent: 'on this agent'}[guard] || '(set on ' + guard + ')') + '. ');
  const link = node('a', '', 'Change');
  link.href = '#/agents/' + encodeURIComponent(agentId) + '/abilities';
  link.setAttribute('aria-label', 'Change the Tool guard in Abilities');
  note.append(link);
  return note;
}

/** "Connected now": every assistant connected to this agent, at any level. Cancel and Create a token
 *  act at once, apart from the page's draft. Built once and kept across level switches. */
export function buildConnectedNow({agentId, request}) {
  const connected = node('div', 'oa-connected');
  connected.append(node('h3', 'oa-connect-title', 'Connected now, all levels'));
  const said = node('p', 'oa-note');
  said.setAttribute('role', 'status');
  connected.append(said);
  mountConnectedAgents(connected, request, {agent: agentId}).then(() => said.remove(), error => { said.textContent = 'Could not be loaded: ' + error.message; });
  return connected;
}

/** The card for one level. `connected` (buildConnectedNow) goes at its end; `element.mark(keys)`
 *  tints the rows whose keys ('way/<id>', 'findable') hold waiting edits. */
export function buildOutsideAccess({data, levelId, scope, request, connected}) {
  const facts = data.outside_agents;
  const level = () => data.capability_levels.levels[levelId];
  const isOn = way => level().outside_access?.[way] === true;
  const element = node('section', 'card oa-card');
  element.append(node('h2', 'card-title', 'Connections'),
    node('p', 'card-hint', 'For assistants like Claude, at the ' + (level().name || levelId) + ' level.'));
  if (!facts.enabled) {
    const off = node('p', 'oa-note is-warning', 'Switched off for the whole app. ');
    if (facts.can_switch) {
      const link = node('a', '', 'All Settings');
      link.href = '/app?tab=app&appView=all-settings';
      off.append(link);
    } else off.append('Ask an administrator.');
    element.append(off);
  } else if (!facts.addresses) {
    element.append(node('p', 'oa-note is-warning', 'The app needs a public https address first.'));
  }
  const rows = new Map();
  const list = createConfigList(element, {label: 'Ways to connect'});
  for (const way of WAYS) {
    // While the app-wide switch is off a way can only be closed.
    const row = createToggleRow(list, {title: way.title,
      hint: way.hint + (way.id === 'mcp_tools' && levelId === 'operator' && facts.administrator_tools ? ' Includes administrator tools.' : ''),
      value: isOn(way.id), disabled: !facts.enabled && !isOn(way.id), draft: true,
      onSave: async on => {
        const next = structuredClone(level());
        next.outside_access = {...next.outside_access, [way.id]: on};
        const saved = await request(scope + '/capability-levels/' + encodeURIComponent(levelId), 'PUT',
          {expected_revision: data.capability_levels.revision, level: next});
        data.capability_levels = saved.capability_levels;
        if (!on && !facts.enabled) row.setDisabled(true);
        refresh();
      }});
    rows.set('way/' + way.id, row.row);
  }
  const guard = toolGuard(data, levelId);
  if (guard !== 'on') element.append(guardNote(guard, data.agent_id));
  if (levelId === 'visitor') {
    const note = node('p', 'oa-note', facts.visitors ? 'Works without an account.' : 'Visitors can’t connect yet. Let them in under ');
    if (!facts.visitors) {
      const link = node('a', '', 'Members and access');
      link.href = '#/agents/' + encodeURIComponent(data.agent_id) + '/members';
      note.append(link, '.');
    }
    element.append(note);
  }
  let marked = new Set();
  const paint = () => { for (const [key, row] of rows) _markDrafted(row, marked.has(key), {fit: false}); };
  const connect = node('div', 'oa-connect');
  element.append(connect);
  if (connected) element.append(connected);
  function refresh() {
    connect.replaceChildren();
    if (!facts.enabled || !facts.addresses) return;
    const {common, mcp, a2a} = facts.addresses;
    connect.append(node('h3', 'oa-connect-title', 'Links, all levels'),
      WAYS.some(way => isOn(way.id)) ? node('p', 'oa-note', 'Add one in the assistant as a custom connector.')
        : node('p', 'oa-note is-warning', 'Turn on a connection above first.'));
    connect.append(addressList([
      {use: 'This agent (MCP)', address: mcp},
      {use: 'This agent (A2A)', address: isOn('a2a') ? a2a : ''},
      {use: 'Any agent in this app (MCP)', address: common},
    ]));
    const found = createConfigList(connect, {label: 'Link setting'});
    const search = createToggleRow(found, {title: 'Can be found by name', value: facts.findable === true, draft: true, hint: 'Through the link for any agent.',
      onSave: async on => {
        await request('/models' + scope + '/findable', 'PUT', {findable: on});
        facts.findable = on;
      }});
    rows.set('findable', search.row);
    paint();
  }
  refresh();
  element.mark = keys => { marked = keys; paint(); };
  return element;
}
